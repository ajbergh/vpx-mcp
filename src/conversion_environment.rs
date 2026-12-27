//! Environment discovery for emulator-system conversions (C10).
//!
//! `--doctor` reports what a conversion session needs to find by hand: the
//! player executable, its log file, the script folders with `core.vbs` and
//! `VPMKeys.vbs`, the ROM folder, the player plugins and the per-table
//! `.ini`/`.nix` sidecars that place the ScoreView window. Read-only: nothing is
//! launched, nothing is written, and no ROM content is read.
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Bounded scans.
const MAX_SCRIPT_ROOTS: usize = 16;
const MAX_ROM_ENTRIES: usize = 50_000;
const MAX_TABLES: usize = 400;
const MAX_SIDECAR_BYTES: u64 = 256 * 1024;
const MAX_INI_BYTES: u64 = 1024 * 1024;
const MAX_NVRAM_ENTRIES: usize = 50_000;

#[derive(Debug, Serialize)]
pub struct Player {
    pub found: bool,
    pub path: Option<String>,
    /// Not probed: reading it would require launching the player.
    pub version: Option<String>,
    pub source: &'static str,
}

#[derive(Debug, Serialize)]
pub struct LogFile {
    pub path: Option<String>,
    pub exists: bool,
    pub mtime_unix_seconds: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct ScriptRoot {
    pub alias: String,
    pub path: String,
    pub core_vbs: bool,
    pub vpmkeys_vbs: bool,
}

#[derive(Debug, Serialize)]
pub struct Roms {
    pub root: Option<String>,
    pub entries: usize,
    pub vpmu_roms: usize,
}

#[derive(Debug, Serialize)]
pub struct Plugins {
    pub vpinmame: bool,
    pub vpmu: bool,
}

#[derive(Debug, Serialize)]
pub struct Nvram {
    /// NVRAM folder (`...\nvram`) of the player's PinMAME/VPMU installation.
    pub root: Option<String>,
    /// Where the folder was resolved from: `VPX_NVRAM_DIR`, `player_pinmame`,
    /// `player_nvram`, `VPinballX.ini`, `appdata_pinmame` or `none`.
    pub source: &'static str,
}

#[derive(Debug, Serialize)]
pub struct TableLayout {
    pub table: String,
    pub ini: Option<String>,
    pub nix: Option<String>,
    /// ScoreView `[left, top, right, bottom]` when all four are stored.
    pub scoreview_rect: Option<[i64; 4]>,
    /// A sidecar `<table>.vbs` beside the table that Visual Pinball loads
    /// instead of the embedded script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidecar_script: Option<crate::sidecar_script::SidecarScript>,
}

#[derive(Debug, Serialize)]
pub struct ConversionEnvironment {
    pub player: Player,
    pub log: LogFile,
    pub script_roots: Vec<ScriptRoot>,
    pub roms: Roms,
    pub plugins: Plugins,
    pub nvram: Nvram,
    pub table_layouts: Vec<TableLayout>,
    pub notes: Vec<String>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn mtime(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

fn script_roots(notes: &mut Vec<String>) -> Vec<ScriptRoot> {
    let Some(value) = std::env::var_os("VPX_SCRIPT_ROOTS") else {
        notes.push(
            "no VPX_SCRIPT_ROOTS set; effective-script resolution uses embedded text only".into(),
        );
        return Vec::new();
    };
    let parsed: Result<std::collections::BTreeMap<String, String>, _> =
        serde_json::from_str(&value.to_string_lossy());
    let Ok(roots) = parsed else {
        notes.push("VPX_SCRIPT_ROOTS is not a JSON object of alias to absolute path".into());
        return Vec::new();
    };
    roots
        .into_iter()
        .take(MAX_SCRIPT_ROOTS)
        .map(|(alias, path)| {
            let root = Path::new(&path);
            ScriptRoot {
                core_vbs: root.join("core.vbs").is_file(),
                vpmkeys_vbs: root.join("VPMKeys.vbs").is_file(),
                alias,
                path,
            }
        })
        .collect()
}

fn plugins(player: Option<&Path>) -> Plugins {
    let Some(directory) = player.and_then(Path::parent) else {
        return Plugins {
            vpinmame: false,
            vpmu: false,
        };
    };
    let mut found = Plugins {
        vpinmame: false,
        vpmu: false,
    };
    if let Ok(entries) = std::fs::read_dir(directory.join("plugins")) {
        for entry in entries.flatten().take(256) {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains("vpinmame") {
                found.vpinmame = true;
            }
            if name.contains("vpmu") {
                found.vpmu = true;
            }
        }
    }
    found
}

fn roms(player: Option<&Path>, notes: &mut Vec<String>) -> Roms {
    let Some(root) = player
        .and_then(Path::parent)
        .map(|directory| directory.join("roms"))
        .filter(|path| path.is_dir())
    else {
        notes.push("no roms folder next to the player executable".into());
        return Roms {
            root: None,
            entries: 0,
            vpmu_roms: 0,
        };
    };
    let entries = std::fs::read_dir(&root)
        .map(|listing| listing.flatten().take(MAX_ROM_ENTRIES).count())
        .unwrap_or(0);
    let vpmu_roms = std::fs::read_dir(root.join("vpmu"))
        .map(|listing| listing.flatten().take(MAX_ROM_ENTRIES).count())
        .unwrap_or(0);
    Roms {
        root: Some(root.display().to_string()),
        entries,
        vpmu_roms,
    }
}

/// Reads `PinMAMEPath = ...` from a `VPinballX.ini` candidate, bounded.
fn pinmame_path_from_ini(path: &Path) -> Option<PathBuf> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_INI_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("pinmamepath") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
        }
    }
    None
}

fn nvram_dir_from(
    player: Option<&Path>,
    env_dir: Option<&Path>,
    ini_candidates: &[PathBuf],
    appdata: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    if let Some(dir) = env_dir.filter(|path| path.is_dir()) {
        return Some((dir.to_path_buf(), "VPX_NVRAM_DIR"));
    }
    if let Some(directory) = player.and_then(Path::parent) {
        for name in ["PinMAME", "pinmame", "PinMame"] {
            let base = directory.join(name);
            if base.is_dir() {
                return Some((base.join("nvram"), "player_pinmame"));
            }
        }
        let direct = directory.join("nvram");
        if direct.is_dir() {
            return Some((direct, "player_nvram"));
        }
    }
    for ini in ini_candidates {
        if let Some(pinmame) = pinmame_path_from_ini(ini)
            && (pinmame.is_dir() || pinmame.join("nvram").is_dir())
        {
            return Some((pinmame.join("nvram"), "VPinballX.ini"));
        }
    }
    if let Some(base) = appdata.map(|appdata| appdata.join("VPinballX")) {
        for candidate in [
            base.join("10.9").join("PinMAME").join("nvram"),
            base.join("PinMAME").join("nvram"),
            base.join("10.9").join("pinmame").join("nvram"),
            base.join("10.9").join("nvram"),
        ] {
            if candidate.is_dir() {
                return Some((candidate, "appdata_pinmame"));
            }
        }
    }
    None
}

/// Resolves the player's NVRAM folder the same way `--doctor` reports the rest
/// of the conversion environment: `VPX_NVRAM_DIR`, then the PinMAME folder
/// next to the player executable, then `PinMAMEPath` in `VPinballX.ini` and
/// finally `%APPDATA%\VPinballX` candidates. Read-only.
pub fn nvram_dir(player: Option<&Path>) -> Option<(PathBuf, &'static str)> {
    let env_dir = env_path("VPX_NVRAM_DIR");
    let appdata = env_path("APPDATA");
    let ini_candidates = appdata
        .as_ref()
        .map(|appdata| {
            let base = appdata.join("VPinballX");
            vec![
                base.join("10.9").join("VPinballX.ini"),
                base.join("VPinballX.ini"),
            ]
        })
        .unwrap_or_default();
    nvram_dir_from(
        player,
        env_dir.as_deref(),
        &ini_candidates,
        appdata.as_deref(),
    )
}

/// Resolves one ROM's NVRAM file (`<rom>.nv`) under the doctor-resolved NVRAM
/// folder. VPMU and PinMAME both keep `.nv` files there; the file is only read
/// for its size and SHA-256, never parsed or written. `None` when no folder is
/// found or the ROM name is not a plain file stem.
pub fn resolve_nvram_file(rom: &str, player: Option<&Path>) -> Option<(PathBuf, &'static str)> {
    if rom.is_empty()
        || rom.chars().count() > 128
        || !rom
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        || rom.contains("..")
    {
        return None;
    }
    let (directory, source) = nvram_dir(player)?;
    let candidate = directory.join(format!("{rom}.nv"));
    if candidate.is_file() {
        return Some((candidate, source));
    }
    let wanted = format!("{rom}.nv");
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten().take(MAX_NVRAM_ENTRIES) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(&wanted) {
                return Some((entry.path(), source));
            }
        }
    }
    Some((candidate, source))
}

/// Default `vpinball.log` path under `%APPDATA%\VPinballX` — the 10.9 build
/// folder first, then the root, as `--doctor` reports it. `None` when `APPDATA`
/// is not set.
pub fn default_log_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("VPinballX")
            .join("10.9")
            .join("vpinball.log")
    })
}

fn log_file(notes: &mut Vec<String>) -> LogFile {
    let candidates = std::env::var_os("APPDATA")
        .map(|appdata| {
            let base = PathBuf::from(appdata).join("VPinballX");
            vec![
                base.join("10.9").join("vpinball.log"),
                base.join("vpinball.log"),
            ]
        })
        .unwrap_or_default();
    for path in &candidates {
        if path.is_file() {
            return LogFile {
                path: Some(path.display().to_string()),
                exists: true,
                mtime_unix_seconds: mtime(path),
            };
        }
    }
    notes.push("no vpinball.log found under %APPDATA%\\VPinballX".into());
    LogFile {
        path: candidates.first().map(|path| path.display().to_string()),
        exists: false,
        mtime_unix_seconds: None,
    }
}

/// Reads `key = value` pairs of the ScoreView placement from an ini sidecar.
fn scoreview_rect(path: &Path) -> Option<[i64; 4]> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_SIDECAR_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let mut values = [None; 4];
    let keys = [
        "scoreview_left",
        "scoreview_top",
        "scoreview_right",
        "scoreview_bottom",
    ];
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if let Some(index) = keys.iter().position(|name| *name == key) {
            values[index] = value.trim().parse::<i64>().ok();
        }
    }
    Some([values[0]?, values[1]?, values[2]?, values[3]?])
}

/// ScoreView `[left, top, right, bottom]` of one table, from its `.ini`
/// sidecar and then its `.nix` sidecar, when all four values are stored.
pub fn table_scoreview_rect(table: &Path) -> Option<[i64; 4]> {
    for extension in ["ini", "nix"] {
        let sidecar = table.with_extension(extension);
        if sidecar.is_file()
            && let Some(rect) = scoreview_rect(&sidecar)
        {
            return Some(rect);
        }
    }
    None
}

fn table_layouts(root: Option<&Path>, deep: bool) -> Vec<TableLayout> {
    let Some(root) = root else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut tables: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vpx"))
        })
        .take(if deep { MAX_TABLES } else { 1 })
        .collect();
    tables.sort();
    tables
        .into_iter()
        .map(|table| {
            let ini = table.with_extension("ini");
            let nix = table.with_extension("nix");
            let ini = ini.is_file().then(|| ini.display().to_string());
            let nix = nix.is_file().then(|| nix.display().to_string());
            let scoreview_rect = ini
                .as_ref()
                .and_then(|path| scoreview_rect(Path::new(path)));
            let sidecar_script = crate::sidecar_script::find(&table);
            TableLayout {
                table: table
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                ini,
                nix,
                scoreview_rect,
                sidecar_script,
            }
        })
        .collect()
}

/// Probes the conversion environment. `tables_root` is `VPX_TABLES_ROOT` when
/// the caller already resolved it; `deep` scans every table for sidecars.
pub fn probe(tables_root: Option<&Path>, deep: bool) -> ConversionEnvironment {
    let mut notes = Vec::new();
    let player_env = env_path("VPX_PLAYER_EXE");
    let player_path = player_env.clone().filter(|path| path.is_file());
    if player_path.is_none() {
        notes.push("no VPX_PLAYER_EXE pointing at a player executable".into());
    }
    let player = match &player_path {
        Some(path) => Player {
            found: true,
            path: Some(path.display().to_string()),
            version: None,
            source: "VPX_PLAYER_EXE",
        },
        None => Player {
            found: false,
            path: player_env.map(|path| path.display().to_string()),
            version: None,
            source: "VPX_PLAYER_EXE",
        },
    };
    let script_roots = script_roots(&mut notes);
    let log = log_file(&mut notes);
    let roms = roms(player_path.as_deref(), &mut notes);
    let plugins = plugins(player_path.as_deref());
    let nvram = match nvram_dir(player_path.as_deref()) {
        Some((root, source)) => Nvram {
            root: Some(root.display().to_string()),
            source,
        },
        None => {
            notes.push(
                "no NVRAM folder found via VPX_NVRAM_DIR, the player's PinMAME folder or VPinballX.ini PinMAMEPath"
                    .into(),
            );
            Nvram {
                root: None,
                source: "none",
            }
        }
    };
    let table_layouts = table_layouts(tables_root, deep);
    for layout in &table_layouts {
        if let Some(sidecar) = &layout.sidecar_script {
            notes.push(format!(
                "{} has sidecar script {}; Visual Pinball loads it instead of the embedded script",
                layout.table, sidecar.file
            ));
        }
    }
    ConversionEnvironment {
        player,
        log,
        script_roots,
        roms,
        plugins,
        nvram,
        table_layouts,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoreview_rect_reads_only_a_complete_placement() {
        let dir = tempfile::tempdir().unwrap();
        let ini = dir.path().join("Table.ini");
        std::fs::write(
            &ini,
            "ScoreView_Left = 2260\nscoreview_top = 0\nScoreView_Right = 3440\nScoreView_Bottom = 760\n",
        )
        .unwrap();
        assert_eq!(scoreview_rect(&ini), Some([2260, 0, 3440, 760]));
        std::fs::write(&ini, "ScoreView_Left = 2260\n").unwrap();
        assert_eq!(scoreview_rect(&ini), None);
    }

    #[test]
    fn nvram_dir_prefers_the_player_pinmame_folder_and_reads_ini_paths() {
        let dir = tempfile::tempdir().unwrap();
        let player = dir.path().join("VPinballX_BGFX64.exe");
        std::fs::write(&player, b"fixture").unwrap();
        let pinmame = dir.path().join("PinMAME");
        std::fs::create_dir_all(pinmame.join("nvram")).unwrap();
        let (root, source) = nvram_dir_from(Some(&player), None, &[], None).unwrap();
        assert_eq!(root, pinmame.join("nvram"));
        assert_eq!(source, "player_pinmame");

        // An explicit environment directory wins over the player layout.
        let explicit = dir.path().join("custom-nvram");
        std::fs::create_dir_all(&explicit).unwrap();
        let (root, source) = nvram_dir_from(Some(&player), Some(&explicit), &[], None).unwrap();
        assert_eq!(root, explicit);
        assert_eq!(source, "VPX_NVRAM_DIR");

        // Without a local PinMAME folder, PinMAMEPath in VPinballX.ini is used.
        let other = tempfile::tempdir().unwrap();
        let ini_pinmame = other.path().join("PinMAME");
        std::fs::create_dir_all(ini_pinmame.join("nvram")).unwrap();
        let ini = other.path().join("VPinballX.ini");
        std::fs::write(
            &ini,
            format!("[Plugin.VPMU]\nPinMAMEPath = {}\n", ini_pinmame.display()),
        )
        .unwrap();
        let lone_player = other.path().join("lone/VPinballX_BGFX64.exe");
        std::fs::create_dir_all(lone_player.parent().unwrap()).unwrap();
        std::fs::write(&lone_player, b"fixture").unwrap();
        let (root, source) = nvram_dir_from(Some(&lone_player), None, &[ini], None).unwrap();
        assert_eq!(root, ini_pinmame.join("nvram"));
        assert_eq!(source, "VPinballX.ini");
    }

    #[test]
    fn nvram_file_resolution_accepts_only_plain_rom_stems() {
        let dir = tempfile::tempdir().unwrap();
        let nvram = dir.path().join("nvram");
        std::fs::create_dir_all(&nvram).unwrap();
        std::fs::write(nvram.join("acdr_087h.nv"), b"nv-data").unwrap();
        let exe = dir.path().join("VPinballX_BGFX64.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        let (path, source) = resolve_nvram_file("acdr_087h", Some(&exe)).unwrap();
        assert_eq!(path, nvram.join("acdr_087h.nv"));
        assert_eq!(source, "player_nvram");
        assert!(resolve_nvram_file("../acdr_087h", Some(&exe)).is_none());
        assert!(resolve_nvram_file("acdr/087h", Some(&exe)).is_none());
    }

    #[test]
    fn table_layouts_reports_sidecars_and_probe_notes_missing_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let table = dir.path().join("Table.vpx");
        std::fs::write(&table, b"not a table").unwrap();
        std::fs::write(dir.path().join("Table.ini"), "ScoreView_Left = 1\n").unwrap();
        let layouts = table_layouts(Some(dir.path()), false);
        assert_eq!(layouts.len(), 1);
        assert_eq!(layouts[0].table, "Table.vpx");
        assert!(layouts[0].ini.is_some());
        assert!(layouts[0].nix.is_none());
        assert!(layouts[0].sidecar_script.is_none());
        let environment = probe(Some(dir.path()), false);
        assert!(
            environment
                .notes
                .iter()
                .any(|note| note.contains("VPX_PLAYER_EXE"))
        );
    }

    #[test]
    fn table_layouts_report_a_sidecar_script_and_probe_notes_it() {
        let dir = tempfile::tempdir().unwrap();
        let table = dir.path().join("Table.vpx");
        std::fs::write(&table, b"not a table").unwrap();
        std::fs::write(dir.path().join("Table.vbs"), b"Option Explicit\r\n").unwrap();
        let layouts = table_layouts(Some(dir.path()), false);
        let sidecar = layouts[0].sidecar_script.as_ref().expect("sidecar script");
        assert_eq!(sidecar.file, "Table.vbs");
        assert_eq!(sidecar.bytes, 17);
        assert!(sidecar.sha256.is_some());
        let environment = probe(Some(dir.path()), false);
        assert!(
            environment
                .notes
                .iter()
                .any(|note| note.contains("sidecar script Table.vbs"))
        );
    }
}
