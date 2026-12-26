//! Known-good runtime control: bind a retrieved candidate and a manual
//! checklist to exact digests without ever certifying gameplay.
//!
//! The operator supplies one JSON request on stdin describing the retrieved
//! candidate, the download checksum list, the player profile, the checklist
//! observations and any recorded boot failures. The command reads the
//! candidate and checksum list, never writes and never launches Visual
//! Pinball. A manual checklist item can only be satisfied by an independent
//! human observation: automation and author observations stay rejected, so a
//! skipped or self-certified checklist always reports `needs_evidence`.
use crate::change_plan::sha;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use vpin::vpx;

const MAX_CLI_INPUT_BYTES: usize = 1024 * 1024;
const MAX_OBSERVATIONS: usize = 64;
const MAX_FAILURES: usize = 64;
const MAX_CHECKSUM_BYTES: u64 = 256 * 1024;
/// Manual checklist items carried by the roadmap ledger for this control.
pub const REQUIRED_ITEMS: [&str; 5] = ["RC-05", "RC-06", "RC-09", "RC-17", "RC-19"];
const MANUAL_OBSERVER: &str = "independent_human";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub candidate: Candidate,
    #[serde(default)]
    pub checksums: Option<Checksums>,
    pub player: Player,
    #[serde(default)]
    pub checklist: Vec<Observation>,
    #[serde(default)]
    pub known_failures: Vec<KnownFailure>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// Path to the retrieved candidate copy. Never modified.
    pub path: String,
    /// Digest published for the download the operator intended to retrieve.
    pub expected_sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checksums {
    /// Path to the downloaded `SHA256SUMS.txt` style list.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub build: u32,
    pub platform: String,
    /// Optional digest of the player executable actually used.
    #[serde(default)]
    pub executable_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    /// Roadmap ledger item, for example `RC-19`.
    pub item: String,
    /// `pass`, `fail`, `pending` or `skipped`.
    pub state: String,
    /// `independent_human`, `automation` or `author`.
    pub observer: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownFailure {
    pub fixture_sha256: String,
    /// `boot`, `launch` or `playtest`.
    pub stage: String,
    pub observed: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `control_verified`, `needs_evidence` or `rejected`.
    pub verdict: &'static str,
    pub issues: Vec<&'static str>,
    pub candidate: CandidateResult,
    pub player: Player,
    pub checklist: Vec<ChecklistResult>,
    pub required_items: Vec<&'static str>,
    pub pending_items: Vec<String>,
    pub known_failures: Vec<KnownFailure>,
    pub runtime_tested: bool,
    /// Independent human sign-off was actually supplied. Never inferred.
    pub manual_sign_off: bool,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct CandidateResult {
    pub sha256: Option<String>,
    pub expected_sha256: String,
    pub digest_matches: bool,
    pub checksum_listed: Option<bool>,
    pub readable: bool,
    pub format_version: Option<u32>,
    pub game_items: Option<u32>,
    pub known_failure: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ChecklistResult {
    pub item: String,
    pub state: String,
    pub observer: String,
    pub accepted: bool,
    pub reason: Option<&'static str>,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a `SHA256SUMS.txt` style list names this digest for this file name.
fn checksum_lists(text: &str, file_name: &str, digest: &str) -> bool {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(listed_digest) = parts.next() else {
            continue;
        };
        let listed_name = parts.next().unwrap_or_default().trim_start_matches('*');
        if listed_digest == digest
            && listed_name
                .rsplit(['/', '\\'])
                .next()
                .is_some_and(|name| name == file_name)
        {
            return true;
        }
    }
    false
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    if !is_sha256(&request.candidate.expected_sha256) {
        bail!("candidate.expected_sha256 must be a lowercase SHA-256");
    }
    if request.player.build == 0 || request.player.platform.trim().is_empty() {
        bail!("player.build and player.platform are required");
    }
    if request.player.build < crate::runtime_receipt::MINIMUM_PLAYER_BUILD {
        bail!(
            "player.build {} is below the minimum supported 10.9 build {}",
            request.player.build,
            crate::runtime_receipt::MINIMUM_PLAYER_BUILD
        );
    }
    if request
        .player
        .executable_sha256
        .as_deref()
        .is_some_and(|digest| !is_sha256(digest))
    {
        bail!("player.executable_sha256 must be a lowercase SHA-256 when supplied");
    }
    if request.checklist.len() > MAX_OBSERVATIONS {
        bail!("checklist exceeds the {MAX_OBSERVATIONS}-observation limit");
    }
    if request.known_failures.len() > MAX_FAILURES {
        bail!("known_failures exceeds the {MAX_FAILURES}-record limit");
    }
    let mut seen_items = std::collections::BTreeSet::new();
    for observation in &request.checklist {
        if !seen_items.insert(observation.item.as_str()) {
            bail!(
                "duplicate checklist observation for item '{}'",
                observation.item
            );
        }
        if !matches!(
            observation.state.as_str(),
            "pass" | "fail" | "pending" | "skipped"
        ) {
            bail!("unsupported checklist state '{}'", observation.state);
        }
        if !matches!(
            observation.observer.as_str(),
            MANUAL_OBSERVER | "automation" | "author"
        ) {
            bail!("unsupported checklist observer '{}'", observation.observer);
        }
    }
    for failure in &request.known_failures {
        if !is_sha256(&failure.fixture_sha256) {
            bail!("known failure fixture_sha256 must be a lowercase SHA-256");
        }
        if !matches!(failure.stage.as_str(), "boot" | "launch" | "playtest") {
            bail!("unsupported known failure stage '{}'", failure.stage);
        }
    }
    Ok(())
}

/// Evaluates one runtime control request. Read-only.
pub fn evaluate(request: &Request) -> Result<Report> {
    validate(request)?;
    let path = Path::new(&request.candidate.path);
    let mut issues: Vec<&'static str> = Vec::new();
    let digest = fs::read(path).ok().map(|bytes| sha(&bytes));
    let digest_matches = digest.as_deref() == Some(request.candidate.expected_sha256.as_str());
    if digest.is_none() {
        issues.push("candidate_unreadable");
    } else if !digest_matches {
        issues.push("candidate_digest_mismatch");
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let checksum_listed = request.checksums.as_ref().map(|checksums| {
        fs::read(Path::new(&checksums.path))
            .ok()
            .filter(|bytes| bytes.len() as u64 <= MAX_CHECKSUM_BYTES)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| {
                digest
                    .as_deref()
                    .is_some_and(|digest| checksum_lists(&text, &file_name, digest))
            })
    });
    if checksum_listed == Some(false) {
        issues.push("checksum_list_mismatch");
    }
    let parsed = vpx::open(path).ok().and_then(|mut file| {
        let version = file.read_version().ok()?.u32();
        let gamedata = file.read_gamedata().ok()?;
        Some((version, gamedata.gameitems_size))
    });
    let known_failure = digest.as_ref().and_then(|digest| {
        request
            .known_failures
            .iter()
            .find(|failure| &failure.fixture_sha256 == digest)
            .map(|failure| format!("{}: {}", failure.stage, failure.observed))
    });
    if known_failure.is_some() {
        issues.push("candidate_matches_recorded_failure");
    }
    let mut checklist = Vec::new();
    for observation in &request.checklist {
        let reason = if observation.observer != MANUAL_OBSERVER {
            Some("manual item requires an independent human observer")
        } else if observation.state == "pass" && parsed.is_none() {
            Some("candidate could not be opened")
        } else {
            None
        };
        let accepted = reason.is_none() && matches!(observation.state.as_str(), "pass" | "fail");
        checklist.push(ChecklistResult {
            item: observation.item.clone(),
            state: observation.state.clone(),
            observer: observation.observer.clone(),
            accepted,
            reason,
        });
    }
    if checklist
        .iter()
        .any(|result| result.accepted && result.state == "fail")
    {
        issues.push("checklist_failure_observed");
    }
    let pending_items: Vec<String> = REQUIRED_ITEMS
        .iter()
        .filter(|item| {
            !checklist.iter().any(|result| {
                result.item == **item
                    && result.accepted
                    && result.state == "pass"
                    && result.reason.is_none()
            })
        })
        .map(|item| (*item).to_owned())
        .collect();
    let manual_sign_off = pending_items.is_empty();
    let verdict = if !issues.is_empty() {
        "rejected"
    } else if manual_sign_off {
        "control_verified"
    } else {
        "needs_evidence"
    };
    Ok(Report {
        schema_version: 1,
        verdict,
        issues,
        candidate: CandidateResult {
            sha256: digest,
            expected_sha256: request.candidate.expected_sha256.clone(),
            digest_matches,
            checksum_listed,
            readable: parsed.is_some(),
            format_version: parsed.as_ref().map(|(version, _)| *version),
            game_items: parsed.as_ref().map(|(_, items)| *items),
            known_failure,
        },
        player: request.player.clone(),
        checklist,
        required_items: REQUIRED_ITEMS.to_vec(),
        pending_items,
        known_failures: request.known_failures.clone(),
        runtime_tested: verdict == "control_verified",
        manual_sign_off,
        note: "A verified control records supplied evidence only. It does not certify gameplay, and automation or author observations never satisfy a manual checklist item.",
    })
}

enum CliFailure {
    InvalidInput(String),
    InputIo,
    OutputIo,
}

fn run_cli() -> std::result::Result<(), CliFailure> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((MAX_CLI_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| CliFailure::InputIo)?;
    if input.len() > MAX_CLI_INPUT_BYTES {
        return Err(CliFailure::InvalidInput(format!(
            "input exceeds the {MAX_CLI_INPUT_BYTES}-byte limit"
        )));
    }
    let request: Request = serde_json::from_slice(&input)
        .map_err(|error| CliFailure::InvalidInput(format!("invalid request JSON: {error}")))?;
    let report = evaluate(&request).map_err(|error| CliFailure::InvalidInput(error.to_string()))?;
    let output = serde_json::to_vec_pretty(&report).map_err(|_| CliFailure::OutputIo)?;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&output)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
        .map_err(|_| CliFailure::OutputIo)
}

/// Entry point for `--runtime-control`; the request arrives on stdin.
pub fn cli() -> u8 {
    match run_cli() {
        Ok(()) => 0,
        Err(CliFailure::InvalidInput(message)) => {
            eprintln!("VPX_RUNTIME_CONTROL_INVALID_INPUT: {message}");
            2
        }
        Err(CliFailure::InputIo) => {
            eprintln!("VPX_RUNTIME_CONTROL_INPUT_IO: unable to read stdin");
            3
        }
        Err(CliFailure::OutputIo) => {
            eprintln!("VPX_RUNTIME_CONTROL_OUTPUT_IO: unable to write report to stdout");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn digest(byte: char) -> String {
        std::iter::repeat_n(byte, 64).collect()
    }

    #[test]
    fn checksum_lists_match_digest_and_file_name() {
        let first = digest('a');
        let text = format!("{first}  Table.vpx\n{} *Other.vpx\n", digest('b'));
        assert!(checksum_lists(&text, "Table.vpx", &first));
        assert!(checksum_lists(&text, "Other.vpx", &digest('b')));
        assert!(!checksum_lists(&text, "Table.vpx", &digest('b')));
        assert!(!checksum_lists(&text, "Renamed.vpx", &first));
        assert!(!checksum_lists("", "Table.vpx", &first));
    }

    #[test]
    fn invalid_requests_are_refused_before_any_read() {
        let base = json!({
            "schema_version": 1,
            "candidate": {"path": "missing.vpx", "expected_sha256": digest('a')},
            "player": {"build": 7328, "platform": "windows"},
        });
        let mut request: Request = serde_json::from_value(base.clone()).unwrap();
        request.schema_version = 2;
        assert!(validate(&request).is_err());
        let mut request: Request = serde_json::from_value(base.clone()).unwrap();
        request.candidate.expected_sha256 = "ABC".into();
        assert!(validate(&request).is_err());
        let mut request: Request = serde_json::from_value(base.clone()).unwrap();
        request.player.build = 0;
        assert!(validate(&request).is_err());
        let mut request: Request = serde_json::from_value(base.clone()).unwrap();
        request.checklist.push(Observation {
            item: "RC-19".into(),
            state: "maybe".into(),
            observer: MANUAL_OBSERVER.into(),
            note: None,
        });
        assert!(validate(&request).is_err());
        let mut request: Request = serde_json::from_value(base.clone()).unwrap();
        request.checklist.push(Observation {
            item: "RC-19".into(),
            state: "pass".into(),
            observer: "robot".into(),
            note: None,
        });
        assert!(validate(&request).is_err());
        let mut request: Request = serde_json::from_value(base).unwrap();
        request.known_failures.push(KnownFailure {
            fixture_sha256: digest('c'),
            stage: "render".into(),
            observed: "not a stage".into(),
        });
        assert!(validate(&request).is_err());
    }

    #[test]
    fn duplicate_and_failed_checklist_entries_cannot_verify() {
        let base = json!({
            "schema_version": 1,
            "candidate": {"path": "missing.vpx", "expected_sha256": digest('a')},
            "player": {"build": 7328, "platform": "windows"},
        });
        let mut dup: Request = serde_json::from_value(base.clone()).unwrap();
        dup.checklist.push(Observation {
            item: "RC-19".into(),
            state: "fail".into(),
            observer: MANUAL_OBSERVER.into(),
            note: None,
        });
        dup.checklist.push(Observation {
            item: "RC-19".into(),
            state: "pass".into(),
            observer: MANUAL_OBSERVER.into(),
            note: None,
        });
        assert!(validate(&dup).is_err());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Control.vpx");
        vpx::new_minimal_vpx(&path).unwrap();
        let sha_hex = sha(&std::fs::read(&path).unwrap());
        let mut checklist: Vec<Observation> = REQUIRED_ITEMS
            .iter()
            .map(|item| Observation {
                item: (*item).into(),
                state: "pass".into(),
                observer: MANUAL_OBSERVER.into(),
                note: None,
            })
            .collect();
        checklist.push(Observation {
            item: "RC-99".into(),
            state: "fail".into(),
            observer: MANUAL_OBSERVER.into(),
            note: None,
        });
        let req = Request {
            schema_version: 1,
            candidate: Candidate {
                path: path.to_str().unwrap().into(),
                expected_sha256: sha_hex,
            },
            checksums: None,
            player: Player {
                build: 7328,
                platform: "windows".into(),
                executable_sha256: None,
            },
            checklist,
            known_failures: Vec::new(),
        };
        let report = evaluate(&req).unwrap();
        assert_eq!(report.verdict, "rejected");
        assert!(!report.runtime_tested);
        assert!(report.issues.contains(&"checklist_failure_observed"));
    }

    #[test]
    fn unknown_fields_and_states_are_not_guessed() {
        assert!(
            serde_json::from_value::<Request>(json!({
                "schema_version": 1,
                "candidate": {"path": "x.vpx", "expected_sha256": digest('a')},
                "player": {"build": 7328, "platform": "windows"},
                "certified": true,
            }))
            .is_err()
        );
    }
}
