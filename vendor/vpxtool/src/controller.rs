// Modified by VPX MCP. See ../UPSTREAM.md.
//! Lexical controller detection for table scripts.
//!
//! Only the text of the script is inspected: comments are ignored, nothing is
//! executed. Many VPinMAME-era scripts never name their controller object (the
//! `LoadVPM` helper in `core.vbs` creates it), so a `LoadVPM` call counts as
//! PinMAME evidence in the same way `requires_pinmame` does.

/// A COM controller object a script can create.
pub const CONTROLLER_OBJECTS: [(&str, Controller); 4] = [
    ("vpmu.controller", Controller::Vpmu),
    ("spike2vpx.controller", Controller::Spike2Vpx),
    ("unspike.controller", Controller::UnSpike),
    ("vpinmame.controller", Controller::Pinmame),
];

/// The emulated platform whose numbering a script talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Controller {
    /// VPinMAME (SAM and older systems).
    #[serde(rename = "pinmame")]
    Pinmame,
    /// VPMU's spike-emulation controller.
    #[serde(rename = "vpmu")]
    Vpmu,
    /// UnSpike.
    #[serde(rename = "unspike")]
    UnSpike,
    /// Spike2VPX.
    #[serde(rename = "spike2vpx")]
    Spike2Vpx,
    /// PadSpike2.
    #[serde(rename = "padspike2")]
    PadSpike2,
    /// The Spike 2 script helpers (`spike2.vbs`).
    #[serde(rename = "spike2")]
    Spike2,
    /// No controller evidence in the script.
    #[serde(rename = "none")]
    None,
    /// A controller object this build does not know by name.
    #[serde(rename = "unknown")]
    Unknown,
}

impl Controller {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pinmame => "pinmame",
            Self::Vpmu => "vpmu",
            Self::UnSpike => "unspike",
            Self::Spike2Vpx => "spike2vpx",
            Self::PadSpike2 => "padspike2",
            Self::Spike2 => "spike2",
            Self::None => "none",
            Self::Unknown => "unknown",
        }
    }
}

/// Script lines with comments removed, lower-cased, and line endings unified.
fn code_lines(code: &str) -> Vec<String> {
    code.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(|line| {
            let text = match line.find('\'') {
                Some(index) => &line[..index],
                None => line,
            };
            text.trim().to_lowercase()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// Detects the controller a script talks to from its text alone.
///
/// An explicit `CreateObject("<vendor>.Controller")` wins over helper evidence
/// (`spike2.vbs`, `PadSpike2`), which wins over a `LoadVPM` call. A script with
/// no evidence at all reports [`Controller::None`]; one that creates a
/// controller object this build does not know reports [`Controller::Unknown`].
pub fn detect(code: &str) -> Controller {
    let lines = code_lines(code);
    let mut created: Option<Controller> = None;
    let mut unknown_create = false;
    let mut helper: Option<Controller> = None;
    let mut load_vpm = false;
    for line in &lines {
        if line.contains("createobject") {
            for (name, controller) in CONTROLLER_OBJECTS {
                if line.contains(name) {
                    created.get_or_insert(controller);
                }
            }
            if created.is_none() && line.contains("controller") && !unknown_create {
                unknown_create = true;
            }
        }
        if line.contains("spike2.vbs") {
            helper.get_or_insert(Controller::Spike2);
        }
        if line.contains("padspike2") {
            helper.get_or_insert(Controller::PadSpike2);
        }
        if line.contains("loadvpm") && !line.trim_start().starts_with("sub loadvpm") {
            load_vpm = true;
        }
    }
    if let Some(controller) = created {
        return controller;
    }
    if let Some(controller) = helper {
        return controller;
    }
    if load_vpm {
        return Controller::Pinmame;
    }
    if unknown_create {
        return Controller::Unknown;
    }
    Controller::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vpmu_controller_is_detected() {
        let code = "Set Controller = CreateObject(\"VPMU.Controller\")\r\nController.GameName = cGameName\r\n";
        assert_eq!(detect(code), Controller::Vpmu);
    }

    #[test]
    fn load_vpm_is_pinmame_evidence() {
        let code = "Sub ACDC_Init()\r\n LoadVPM \"03060000\", \"Sam.VBS\", 3.54\r\nEnd Sub\r\n";
        assert_eq!(detect(code), Controller::Pinmame);
    }

    #[test]
    fn a_loadvpm_definition_alone_is_not_evidence() {
        let code = "Sub LoadVPM(VirtualCpu, VBSFile, Ver)\r\nEnd Sub\r\n";
        assert_eq!(detect(code), Controller::None);
    }

    #[test]
    fn comments_do_not_count() {
        let code = "' Set Controller = CreateObject(\"VPMU.Controller\")\r\nDim x\r\n";
        assert_eq!(detect(code), Controller::None);
    }

    #[test]
    fn an_unknown_controller_object_is_reported_as_unknown() {
        let code = "Set Controller = CreateObject(\"FutureSystem.Controller\")\r\n";
        assert_eq!(detect(code), Controller::Unknown);
    }

    #[test]
    fn controller_serializes_as_lowercase_id() {
        assert_eq!(
            serde_json::to_string(&Controller::Spike2Vpx).unwrap(),
            "\"spike2vpx\""
        );
        assert_eq!(Controller::Vpmu.as_str(), "vpmu");
    }
}
