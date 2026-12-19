use crate::{
    change_plan::{self, Fingerprint},
    script_analysis::{self, Link},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
};
use vpin::vpx;

const COMPONENTS: &[(&str, &[&str])] = &[
    (
        "vpinball",
        &["VPinballX_BGFX64.exe", "VPinballX64.exe", "VPinballX.exe"],
    ),
    (
        "pinmame",
        &["VPinMAME.dll", "PinMAME/VPinMAME.dll", "PinMAME.dll"],
    ),
    (
        "b2s",
        &["B2SBackglassServer.exe", "Plugins/B2SBackglassServer.dll"],
    ),
    ("dof", &["DirectOutput.dll", "Plugins/DirectOutput.dll"]),
    ("flexdmd", &["FlexDMD.dll", "Plugins/FlexDMD.dll"]),
    ("ultradmd", &["UltraDMD.dll", "Plugins/UltraDMD.dll"]),
];

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptEvidence {
    pub line: usize,
    pub api: String,
    pub literal: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Requirement {
    pub component: String,
    pub evidence_count: usize,
    pub evidence: Vec<ScriptEvidence>,
    pub evidence_truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct UncertainEvidence {
    pub category: String,
    pub line: usize,
    pub api: String,
    pub literal: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ComponentStatus {
    pub component: String,
    pub status: String,
    pub matching_paths: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Installation {
    pub id: String,
    pub components: Vec<ComponentStatus>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_script: Option<crate::script_sources::SelectedScript>,
    pub requirements: Vec<Requirement>,
    pub uncertain_evidence: Vec<UncertainEvidence>,
    pub installations: Vec<Installation>,
    pub configuration_status: String,
    pub limits: Vec<String>,
}

#[derive(Default)]
struct Evidence {
    count: usize,
    rows: Vec<ScriptEvidence>,
}

fn component_for(category: &str) -> Option<&'static str> {
    match category {
        "pinmame" | "pinmame_hint" => Some("pinmame"),
        "b2s" => Some("b2s"),
        "dof" => Some("dof"),
        "flexdmd" => Some("flexdmd"),
        "ultradmd" => Some("ultradmd"),
        _ => None,
    }
}

fn bounded(value: &str) -> String {
    let mut end = value.len().min(256);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

fn canonical_root(path: &Path) -> Result<PathBuf> {
    let root =
        dunce::canonicalize(path).context("Cannot resolve configured cabinet installation root")?;
    if !root.is_dir() {
        bail!("Configured cabinet installation root must be a directory");
    }
    Ok(root)
}

fn configured_root(key: &str) -> Result<Option<PathBuf>> {
    env::var_os(key)
        .map(|value| canonical_root(&PathBuf::from(value)))
        .transpose()
}

fn find_component(root: &Path, candidates: &[&str]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for candidate in candidates {
        let candidate_path = root.join(candidate);
        let resolved = match dunce::canonicalize(&candidate_path) {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if resolved.starts_with(root) && resolved.is_file() {
            found.push((*candidate).to_owned());
        }
    }
    Ok(found)
}

fn installation(id: &str, root: &Path, requirements: &[Requirement]) -> Result<Installation> {
    let mut components = Vec::new();
    for (name, candidates) in COMPONENTS {
        let matching_paths = find_component(root, candidates)?;
        let required = requirements.iter().any(|entry| entry.component == *name);
        let status = match (required, matching_paths.is_empty()) {
            (true, false) => "required_candidate_found",
            (true, true) => "required_candidate_missing",
            (false, false) => "candidate_found_not_referenced",
            (false, true) => "not_detected",
        };
        components.push(ComponentStatus {
            component: (*name).into(),
            status: status.into(),
            matching_paths,
        });
    }
    Ok(Installation {
        id: id.into(),
        components,
    })
}

pub fn audit(path: &Path) -> Result<Report> {
    audit_selected(path, None)
}

pub fn audit_selected(
    path: &Path,
    script: Option<(String, crate::script_sources::SelectedScript, Fingerprint)>,
) -> Result<Report> {
    let root_a = configured_root("VPX_CABINET_INSTALL_A_ROOT")?;
    let root_b = configured_root("VPX_CABINET_INSTALL_B_ROOT")?;
    audit_script(path, root_a.as_deref(), root_b.as_deref(), script)
}

#[cfg(test)]
fn audit_with_roots(path: &Path, root_a: Option<&Path>, root_b: Option<&Path>) -> Result<Report> {
    audit_script(path, root_a, root_b, None)
}

fn audit_script(
    path: &Path,
    root_a: Option<&Path>,
    root_b: Option<&Path>,
    effective: Option<(String, crate::script_sources::SelectedScript, Fingerprint)>,
) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    let (script, effective_script) = if let Some((script, identity, expected)) = effective {
        if source != expected {
            bail!("Table changed after effective script resolution");
        }
        (script, Some(identity))
    } else {
        let mut file = vpx::open(path).context("Cannot open VPX table")?;
        (file.read_gamedata()?.code.string, None)
    };
    let mut by_component = BTreeMap::<String, Evidence>::new();
    let mut uncertain_evidence = Vec::new();
    script_analysis::visit_links(&script, |line, _, link| {
        let Link::Api {
            api,
            category,
            literal,
            ..
        } = link
        else {
            return;
        };
        if let Some(component) = component_for(category) {
            let evidence = by_component.entry(component.into()).or_default();
            evidence.count += 1;
            if evidence.rows.len() < 100 {
                evidence.rows.push(ScriptEvidence {
                    line,
                    api: bounded(api),
                    literal: literal.map(bounded),
                });
            }
        } else if matches!(
            category,
            "com_activation" | "com_or_file_binding" | "external_script_hint" | "dynamic_code"
        ) {
            if uncertain_evidence.len() < 200 {
                uncertain_evidence.push(UncertainEvidence {
                    category: category.into(),
                    line,
                    api: bounded(api),
                    literal: literal.map(bounded),
                });
            }
        }
    })?;
    let requirements: Vec<_> = by_component
        .into_iter()
        .map(|(component, evidence)| Requirement {
            component,
            evidence_count: evidence.count,
            evidence_truncated: evidence.count > evidence.rows.len(),
            evidence: evidence.rows,
        })
        .collect();
    let mut installations = Vec::new();
    if let Some(root) = root_a {
        installations.push(installation("installation_a", &root, &requirements)?);
    }
    if let Some(root) = root_b {
        installations.push(installation("installation_b", &root, &requirements)?);
    }
    if change_plan::fingerprint(path)? != source {
        bail!("Table changed during cabinet dependency audit");
    }
    let configuration_status = match installations.len() {
        0 => "no_installations_configured",
        1 => "one_installation_configured",
        _ => "two_installations_compared",
    };
    Ok(Report {
        schema_version: 1,
        source,
        effective_script,
        requirements,
        uncertain_evidence,
        installations,
        configuration_status: configuration_status.into(),
        limits: vec![
            "Script evidence is lexical; dynamic code, aliases and computed paths may be missed.".into(),
            "Configured roots are administrator-selected; only fixed candidate relative paths are probed.".into(),
            "A missing candidate means not found in the known locations, not proof the component is absent.".into(),
            "No installation files are executed or modified; ROM contents and runtime compatibility are not validated.".into(),
            "External script and GetObject paths remain uncertain and are never opened.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn set_script(path: &Path, script: &str) -> Result<()> {
        let mut file = vpx::open_rw(path)?;
        let mut data = file.read_gamedata()?;
        data.code.string = script.into();
        file.write_gamedata(&data)?;
        Ok(())
    }

    #[test]
    fn compares_two_configured_installations_without_reading_external_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let table_path = directory.path().join("cabinet.vpx");
        let install_a = directory.path().join("install-a");
        let install_b = directory.path().join("install-b");
        fs::create_dir(&install_a)?;
        fs::create_dir(&install_b)?;
        fs::create_dir(install_a.join("Plugins"))?;
        fs::write(install_a.join("Plugins/DirectOutput.dll"), b"fixture")?;
        fs::write(install_a.join("VPinMAME.dll"), b"fixture")?;
        fs::write(install_b.join("VPinballX_BGFX64.exe"), b"fixture")?;
        vpx::new_minimal_vpx(&table_path)?;
        set_script(
            &table_path,
            "Set d = CreateObject(\"DirectOutput.Pinball\"): LoadVPM \"rom\": GetTextFile \"scripts/external.vbs\": ExecuteGlobal code",
        )?;

        let a = canonical_root(&install_a)?;
        let b = canonical_root(&install_b)?;
        let report = audit_with_roots(&table_path, Some(&a), Some(&b))?;
        assert_eq!(report.configuration_status, "two_installations_compared");
        assert_eq!(report.requirements.len(), 2);
        assert_eq!(report.requirements[0].component, "dof");
        assert_eq!(report.requirements[1].component, "pinmame");
        assert!(
            report
                .uncertain_evidence
                .iter()
                .any(|item| item.category == "external_script_hint")
        );
        let a_dof = report.installations[0]
            .components
            .iter()
            .find(|item| item.component == "dof")
            .unwrap();
        let b_dof = report.installations[1]
            .components
            .iter()
            .find(|item| item.component == "dof")
            .unwrap();
        assert_eq!(a_dof.status, "required_candidate_found");
        assert_eq!(a_dof.matching_paths, ["Plugins/DirectOutput.dll"]);
        assert_eq!(b_dof.status, "required_candidate_missing");
        assert_eq!(
            report.source.sha256,
            change_plan::fingerprint(&table_path)?.sha256
        );
        Ok(())
    }
}
