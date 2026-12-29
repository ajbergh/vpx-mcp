//! Phase 04: original, ROM-free playable strip recipes.
//!
//! A design lists typed devices with stable IDs. Each device emits one native
//! game item whose name is derived deterministically from the ID, named
//! collections, and one generated standalone script that separates the ball
//! lifecycle, the scoring handler and the input handlers. A donor script may
//! host nFozzy physics and Fleep mechanical events; the audit rejects
//! duplicate handlers and references to objects that were never generated.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use vpin::vpx::{
    VPX,
    collection::Collection,
    gameitem::{
        GameItemEnum,
        bumper::Bumper,
        dragpoint::DragPoint,
        flasher::Flasher,
        flipper::Flipper,
        gate::Gate,
        hittarget::{HitTarget, TargetType},
        kicker::{Kicker, KickerType},
        light::Light,
        plunger::{Plunger, PlungerType},
        ramp::{Ramp, RampType},
        rubber::Rubber,
        spinner::Spinner,
        trigger::{Trigger, TriggerShape},
        vertex2d::Vertex2D,
        vertex3d::Vertex3D,
        wall::Wall,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KickerRole {
    /// Captures the released ball at the trough.
    Release,
    /// Collects a drained ball.
    Drain,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Device {
    Flipper {
        id: String,
        side: Side,
        x: f32,
        y: f32,
        length: f32,
        strength: f32,
    },
    Plunger {
        id: String,
        x: f32,
        y: f32,
        stroke: f32,
    },
    Gate {
        id: String,
        x: f32,
        y: f32,
        length: f32,
        height: f32,
        rotation: f32,
        /// Direction a ball may pass through the gate. Defaults to `up`,
        /// the shooter-lane exit direction.
        #[serde(default)]
        exit_direction: Option<Direction>,
    },
    Trigger {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
    },
    Kicker {
        id: String,
        role: KickerRole,
        x: f32,
        y: f32,
        radius: f32,
    },
    Target {
        id: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        points: u32,
    },
    /// Pop bumper. Fires `_Hit` and kicks the ball with `force`.
    Bumper {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
        force: f32,
        points: u32,
    },
    /// Spinner. Fires `_Spin` when the ball passes through it.
    Spinner {
        id: String,
        x: f32,
        y: f32,
        length: f32,
        height: f32,
        rotation: f32,
        points: u32,
    },
    /// Flat or wire habitrail following the given centerline points. The
    /// first point sits at `height_bottom`, the last at `height_top`.
    Ramp {
        id: String,
        points: Vec<[f32; 2]>,
        width: f32,
        height_bottom: f32,
        height_top: f32,
        /// Use a four-wire habitrail instead of a solid flat ramp.
        #[serde(default)]
        wire: bool,
    },
    /// Enclosed low lane that carries the ball to an exit kicker at its last
    /// point. The kicker fires `_Hit`, scores and kicks the ball out.
    Subway {
        id: String,
        points: Vec<[f32; 2]>,
        width: f32,
        height: f32,
        /// Exit kicker kick angle in degrees.
        exit_angle: f32,
        /// Exit kicker kick speed in VPU.
        exit_speed: f32,
        #[serde(default)]
        points_awarded: u32,
    },
    /// Slingshot wall: fires `_Slingshot` and kicks the ball with the wall's
    /// slingshot physics.
    Slingshot {
        id: String,
        points: Vec<[f32; 2]>,
        height: f32,
        points_awarded: u32,
        #[serde(default)]
        bottom: Option<f32>,
        #[serde(default)]
        elasticity: Option<f32>,
        #[serde(default)]
        friction: Option<f32>,
        #[serde(default)]
        force: Option<f32>,
        #[serde(default)]
        threshold: Option<f32>,
    },
    /// Drop target bank: fires `_Hit` and drops when struck.
    DropTarget {
        id: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        points: u32,
    },
    /// Target bank: count drop targets laid out along X at `spacing`.
    TargetBank {
        id: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        count: u32,
        spacing: f32,
        points: u32,
    },
    /// Rollover lane switch: fires `_Hit` when the ball passes over it.
    Rollover {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
        points: u32,
    },
    /// Playfield light/insert emitted without an image. It is on by default,
    /// exposed in the `Lamps` collection and does not collide.
    Light {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
        #[serde(default)]
        color: Option<[u8; 3]>,
        intensity: f32,
        #[serde(default)]
        state_group: Option<String>,
    },
    /// Lane-change insert light. Emits a native Light in the `Lamps`
    /// collection and does not collide.
    LaneInsert {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
        #[serde(default)]
        color: Option<[u8; 3]>,
        intensity: f32,
        #[serde(default)]
        state_group: Option<String>,
    },
    /// Playfield flasher emitted without images. Exposed in the `Flashers`
    /// collection and does not collide.
    Flasher {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
        #[serde(default)]
        color: Option<[u8; 3]>,
        height: f32,
        #[serde(default)]
        state_group: Option<String>,
    },
    /// Horizontal GI light group: count Lights laid out at `spacing`.
    GiGroup {
        id: String,
        x: f32,
        y: f32,
        #[serde(default)]
        color: Option<[u8; 3]>,
        count: u32,
        spacing: f32,
        radius: f32,
        intensity: f32,
        #[serde(default)]
        state_group: Option<String>,
    },
    /// Trough collector: acts as the drain collector when no drain kicker is
    /// present, fires `_Hit` and participates in ball inventory.
    Trough {
        id: String,
        x: f32,
        y: f32,
        radius: f32,
    },
    Rubber {
        id: String,
        points: Vec<[f32; 2]>,
        height: f32,
        /// Lower edge of the obstacle in VPU. Defaults to the playfield.
        #[serde(default)]
        bottom: Option<f32>,
        /// Emit a slingshot wall instead of a passive rubber.
        #[serde(default)]
        slingshot: bool,
        /// Slingshot kick strength; defaults to 80 when omitted.
        #[serde(default)]
        kick_force: Option<f32>,
        /// Minimum ball speed to trigger the slingshot; defaults to 0.
        #[serde(default)]
        threshold: Option<f32>,
        /// Optional score awarded by a generated `_Slingshot` handler.
        #[serde(default)]
        points_awarded: u32,
    },
    Wall {
        id: String,
        points: Vec<[f32; 2]>,
        height: f32,
        /// Lower edge of the obstacle in VPU. Defaults to the playfield.
        #[serde(default)]
        bottom: Option<f32>,
    },
}

/// Ball travel direction through a one-way gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    /// Unit vector in table coordinates, where Y increases toward the player.
    pub fn vector(self) -> [f64; 2] {
        match self {
            Self::Up => [0.0, -1.0],
            Self::Down => [0.0, 1.0],
            Self::Left => [-1.0, 0.0],
            Self::Right => [1.0, 0.0],
        }
    }
}

impl Device {
    pub fn id(&self) -> &str {
        match self {
            Self::Flipper { id, .. }
            | Self::Plunger { id, .. }
            | Self::Gate { id, .. }
            | Self::Trigger { id, .. }
            | Self::Kicker { id, .. }
            | Self::Target { id, .. }
            | Self::Bumper { id, .. }
            | Self::Spinner { id, .. }
            | Self::Ramp { id, .. }
            | Self::Subway { id, .. }
            | Self::Slingshot { id, .. }
            | Self::DropTarget { id, .. }
            | Self::TargetBank { id, .. }
            | Self::Rollover { id, .. }
            | Self::Light { id, .. }
            | Self::LaneInsert { id, .. }
            | Self::Flasher { id, .. }
            | Self::GiGroup { id, .. }
            | Self::Trough { id, .. }
            | Self::Rubber { id, .. }
            | Self::Wall { id, .. } => id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Flipper { .. } => "flipper",
            Self::Plunger { .. } => "plunger",
            Self::Gate { .. } => "gate",
            Self::Trigger { .. } => "trigger",
            Self::Kicker { .. } => "kicker",
            Self::Target { .. } => "target",
            Self::Bumper { .. } => "bumper",
            Self::Spinner { .. } => "spinner",
            Self::Ramp { .. } => "ramp",
            Self::Subway { .. } => "subway",
            Self::Slingshot { .. } => "slingshot",
            Self::DropTarget { .. } => "drop_target",
            Self::TargetBank { .. } => "target_bank",
            Self::Rollover { .. } => "rollover",
            Self::Light { .. } => "light",
            Self::LaneInsert { .. } => "lane_insert",
            Self::Flasher { .. } => "flasher",
            Self::GiGroup { .. } => "gi_group",
            Self::Trough { .. } => "trough",
            Self::Rubber { .. } => "rubber",
            Self::Wall { .. } => "wall",
        }
    }
}

/// Native object name for one stable device ID: `flipper.left` -> `FlipperLeft`.
pub fn native_name(id: &str) -> String {
    let mut name = String::new();
    for part in id.split(['.', '_', '-']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            name.extend(first.to_uppercase());
            name.extend(chars);
        }
    }
    if name.is_empty() {
        name.push_str("Device");
    }
    if name.as_bytes()[0].is_ascii_digit() {
        name.insert(0, 'D');
    }
    name
}

fn finite(value: f32, label: &str) -> Result<f32> {
    if !value.is_finite() {
        bail!("{label} must be finite");
    }
    Ok(value)
}

fn drag_points(points: &[[f32; 2]], label: &str) -> Result<Vec<DragPoint>> {
    if points.len() < 3 || points.len() > 64 {
        bail!("{label} needs between 3 and 64 points");
    }
    points
        .iter()
        .map(|[x, y]| {
            Ok(DragPoint {
                x: finite(*x, label)?,
                y: finite(*y, label)?,
                ..Default::default()
            })
        })
        .collect()
}

/// Drag points for an open centerline path (ramps and subways).
fn path_points(points: &[[f32; 2]], label: &str) -> Result<Vec<DragPoint>> {
    if points.len() < 2 || points.len() > 64 {
        bail!("{label} needs between 2 and 64 points");
    }
    points
        .iter()
        .map(|[x, y]| {
            Ok(DragPoint {
                x: finite(*x, label)?,
                y: finite(*y, label)?,
                ..Default::default()
            })
        })
        .collect()
}

/// Native object name of a subway's exit kicker.
pub fn subway_exit_name(id: &str) -> String {
    format!("{}Exit", native_name(id))
}

/// Native object names of a target bank's individual drop targets.
pub fn target_bank_names(id: &str, count: u32) -> Vec<String> {
    let base = native_name(id);
    (1..=count).map(|index| format!("{base}{index}")).collect()
}

pub fn gi_group_names(id: &str, count: u32) -> Vec<String> {
    let base = native_name(id);
    (1..=count).map(|index| format!("{base}{index}")).collect()
}

fn validate_gi_group(count: u32, spacing: f32, radius: f32, intensity: f32) -> Result<()> {
    if !(1..=32).contains(&count) {
        bail!("gi group count must be between 1 and 32");
    }
    if !(1.0..=1000.0).contains(&spacing) {
        bail!("gi group spacing must be between 1 and 1000 VPU");
    }
    if !(1.0..=200.0).contains(&radius) {
        bail!("gi group radius must be between 1 and 200 VPU");
    }
    if !(0.0..=20.0).contains(&intensity) {
        bail!("gi group intensity must be between 0 and 20");
    }
    Ok(())
}

fn light_color(color: Option<[u8; 3]>, default: [u8; 3]) -> vpin::vpx::color::Color {
    let [r, g, b] = color.unwrap_or(default);
    vpin::vpx::color::Color::rgb(r, g, b)
}

fn validate_state_group(group: &Option<String>) -> Result<()> {
    if let Some(group) = group
        && (group.is_empty()
            || group.chars().count() > 25
            || !group
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
    {
        bail!("state_group must use 1 to 25 ASCII letters, digits or '_'");
    }
    Ok(())
}

fn state_group_collection(group: &str) -> String {
    format!("State_{group}")
}

fn validate_target_bank(
    count: u32,
    width: f32,
    height: f32,
    spacing: f32,
    points: u32,
) -> Result<()> {
    if !(1..=16).contains(&count) {
        bail!("target bank count must be between 1 and 16");
    }
    if points == 0 {
        bail!("target bank points must be at least 1");
    }
    if !(1.0..=1000.0).contains(&width) || !(1.0..=1000.0).contains(&height) {
        bail!("target bank dimensions must be between 1 and 1000 VPU");
    }
    if !(1.0..=1000.0).contains(&spacing) {
        bail!("target bank spacing must be between 1 and 1000 VPU");
    }
    if spacing < width {
        bail!("target bank spacing must be at least its target width");
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct DeviceReport {
    pub id: String,
    pub native_name: String,
    pub kind: &'static str,
    pub native_index: usize,
    pub handlers: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Audit {
    pub handlers: Vec<String>,
    pub duplicate_handlers: Vec<String>,
    /// Names declared more than once with `Dim` (or `Const`), across the donor
    /// script and the generated strip.
    pub duplicate_declarations: Vec<String>,
    pub unknown_object_handlers: Vec<String>,
    pub missing_handlers: Vec<String>,
    pub stale_demo_references: Vec<String>,
}

impl Audit {
    pub fn clean(&self) -> bool {
        self.duplicate_handlers.is_empty()
            && self.duplicate_declarations.is_empty()
            && self.unknown_object_handlers.is_empty()
            && self.missing_handlers.is_empty()
            && self.stale_demo_references.is_empty()
    }
}

#[derive(Debug, Serialize)]
pub struct StripReport {
    pub devices: Vec<DeviceReport>,
    pub collections: Vec<String>,
    pub script_bytes: usize,
    pub script_sha256: String,
    pub donor_script_bytes: usize,
    pub audit: Audit,
    pub lifecycle: Lifecycle,
}

/// How the generated strip attaches to the table lifecycle.
#[derive(Debug, Clone, Serialize)]
pub struct Lifecycle {
    /// `standalone` when the strip owns `Table1_*`, `donor_hooked` when it
    /// injects its entry points into a staged donor script.
    pub mode: &'static str,
    pub init: String,
    pub key_down: String,
    pub key_up: String,
    /// Donor handlers that now call into the strip.
    pub hooked: Vec<String>,
}

#[derive(Debug, Clone)]
struct LifecycleNames {
    init: String,
    key_down: String,
    key_up: String,
}

impl LifecycleNames {
    fn standalone() -> Self {
        Self {
            init: "Table1_Init".into(),
            key_down: "Table1_KeyDown".into(),
            key_up: "Table1_KeyUp".into(),
        }
    }
}

/// True when a script defines this handler (case-insensitive).
fn defines_handler(script: &str, name: &str) -> bool {
    handler_names(script)
        .iter()
        .any(|handler| handler.eq_ignore_ascii_case(name))
}

/// First parameter name of a `Sub Name(ByVal Param)` declaration line.
fn first_parameter(line: &str) -> Option<String> {
    let open = line.find('(')?;
    let close = line[open..].find(')')? + open;
    let inner = &line[open + 1..close];
    let first = inner.split(',').next()?.trim();
    let name = first
        .split_whitespace()
        .last()?
        .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

/// Injects forwarding calls into a donor script's own lifecycle handlers.
///
/// The donor text is modified only inside the new candidate; the staged donor
/// file stays byte identical. Forwards `Table1_Init` -> `StripInit` and passes
/// the donor's key parameter through for `Table1_KeyDown` / `Table1_KeyUp`.
fn hook_donor(donor: &str, names: &LifecycleNames) -> Result<(String, Vec<String>)> {
    let mut out = String::with_capacity(donor.len() + 128);
    let mut hooked = Vec::new();
    let mut done_init = false;
    let mut done_down = false;
    let mut done_up = false;
    for line in donor.split_inclusive('\n') {
        out.push_str(line);
        let trimmed = line.trim().to_ascii_lowercase();
        let (target, call, done) = if trimmed.starts_with("sub table1_init") {
            ("Table1_Init", names.init.clone(), &mut done_init)
        } else if trimmed.starts_with("sub table1_keydown") {
            let parameter = first_parameter(line)
                .context("the donor Table1_KeyDown has no parameter to forward to the strip")?;
            (
                "Table1_KeyDown",
                format!("{} {parameter}", names.key_down),
                &mut done_down,
            )
        } else if trimmed.starts_with("sub table1_keyup") {
            let parameter = first_parameter(line)
                .context("the donor Table1_KeyUp has no parameter to forward to the strip")?;
            (
                "Table1_KeyUp",
                format!("{} {parameter}", names.key_up),
                &mut done_up,
            )
        } else {
            continue;
        };
        if *done {
            continue;
        }
        *done = true;
        if !line.ends_with('\n') {
            out.push_str("\r\n");
        }
        out.push_str(&format!("    {call}\r\n"));
        hooked.push(target.to_owned());
    }
    Ok((out, hooked))
}

/// Retired demonstration names that must never reappear in a generated strip.
/// Names that are now legitimate device outputs (`BumperTopLeft`, `RampLeft`)
/// are deliberately not listed.
const STALE_DEMO_NAMES: [&str; 4] = [
    "TargetLab1",
    "TargetLab2",
    "TargetLab3",
    "InsertBumperBonus",
];

/// Strips leading visibility modifiers (`Public`, `Private`, `Static`).
fn without_access_modifier(line: &str) -> (usize, String) {
    let mut offset = 0;
    let trimmed = line.trim_start();
    offset += line.len() - trimmed.len();
    let mut rest = trimmed;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(length) = ["public ", "private ", "static "]
            .iter()
            .find_map(|modifier| lower.starts_with(modifier).then_some(modifier.len()))
        else {
            break;
        };
        let remainder = rest[length..].trim_start();
        offset += rest.len() - remainder.len();
        rest = remainder;
    }
    (offset, rest.to_owned())
}

/// Global-scope handlers of a script. Methods inside `Class ... End Class` are
/// class-scoped and may legitimately repeat across classes, so they are skipped.
fn handler_names(script: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut class_depth: usize = 0;
    for line in script.lines() {
        let code = match line.find('\'') {
            Some(index) => &line[..index],
            None => line,
        };
        let (offset, rest) = without_access_modifier(code);
        let lower = rest.to_ascii_lowercase();
        if lower.starts_with("class ") {
            class_depth += 1;
            continue;
        }
        if lower.starts_with("end class") {
            class_depth = class_depth.saturating_sub(1);
            continue;
        }
        if class_depth > 0 {
            continue;
        }
        for keyword in ["sub ", "function "] {
            if !lower.starts_with(keyword) {
                continue;
            }
            let after = &code[offset + keyword.len()..];
            let name: String = after
                .trim_start()
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

/// Names present in both lists, compared case-insensitively, reported with the
/// spelling from the first list.
fn shared_names(first: &[String], second: &[String]) -> Vec<String> {
    let other: BTreeSet<String> = second
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut seen = BTreeSet::new();
    let mut shared = Vec::new();
    for name in first {
        let lower = name.to_ascii_lowercase();
        if other.contains(&lower) && seen.insert(lower) {
            shared.push(name.clone());
        }
    }
    shared
}

/// Names that occur more than once in one list.
fn repeated_names(names: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut repeated: Vec<String> = Vec::new();
    for name in names {
        let lower = name.to_ascii_lowercase();
        if !seen.insert(lower.clone())
            && !repeated
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name))
        {
            repeated.push(name.clone());
        }
    }
    repeated
}

/// Names declared with `Dim` or `Const` at the global scope of one script.
///
/// Procedure-local declarations are skipped: two procedures may both use `Dim i`
/// without colliding, and a donor script legitimately does so. Trailing
/// comments are ignored.
fn declaration_names(script: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth: usize = 0;
    let mut class_depth: usize = 0;
    for line in script.lines() {
        let code = match line.find('\'') {
            Some(index) => &line[..index],
            None => line,
        };
        let trimmed = code.trim();
        let lower = trimmed.to_ascii_lowercase();
        let (_, unprefixed) = without_access_modifier(trimmed);
        let signature = unprefixed.to_ascii_lowercase();
        if signature.starts_with("class ") {
            class_depth += 1;
            continue;
        }
        if lower.starts_with("end class") {
            class_depth = class_depth.saturating_sub(1);
            continue;
        }
        let closes = lower.starts_with("end sub") || lower.starts_with("end function");
        let opens =
            (signature.starts_with("sub ") || signature.starts_with("function ")) && !closes;
        if opens {
            // A single-line procedure opens and closes on the same line.
            if !signature.contains("end sub") && !signature.contains("end function") {
                depth += 1;
            }
            continue;
        }
        if closes {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth > 0 || class_depth > 0 {
            continue;
        }
        let rest_length = if lower.starts_with("dim ") {
            4
        } else if lower.starts_with("const ") {
            6
        } else {
            continue;
        };
        for part in trimmed[rest_length..].split(',') {
            let name: String = part
                .trim()
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

/// Audits one generated script against the objects the compiler emitted.
///
/// `generated` is the part this compiler emitted; `donor` is the staged donor
/// script in front of it, if any. Only global-scope names count: class methods
/// and procedure-local variables are scoped to their own block and may repeat.
/// Duplicate handlers and declarations mean a name that this compiler emitted
/// and that also exists in the donor (or that this compiler emitted twice).
/// Unknown-object handlers and stale demonstration names are only suspicious
/// inside the generated part: a donor script legitimately handles its own
/// objects.
pub fn audit(object_names: &[String], required: &[String], generated: &str, donor: &str) -> Audit {
    let generated_handlers = handler_names(generated);
    let donor_handlers = handler_names(donor);
    let mut duplicate: BTreeSet<String> = repeated_names(&generated_handlers).into_iter().collect();
    duplicate.extend(shared_names(&generated_handlers, &donor_handlers));
    let generated_declarations = declaration_names(generated);
    let donor_declarations = declaration_names(donor);
    let mut duplicate_declarations: BTreeSet<String> = repeated_names(&generated_declarations)
        .into_iter()
        .collect();
    duplicate_declarations.extend(shared_names(&generated_declarations, &donor_declarations));
    let handlers: Vec<String> = generated_handlers
        .iter()
        .cloned()
        .chain(donor_handlers.iter().cloned())
        .collect();
    let objects: BTreeSet<String> = object_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut unknown = BTreeSet::new();
    for handler in &generated_handlers {
        if matches!(
            handler.as_str(),
            "Table1_Init" | "Table1_KeyDown" | "Table1_KeyUp" | "StripInit"
        ) {
            continue;
        }
        let Some((object, _)) = handler.split_once('_') else {
            continue;
        };
        if !objects.contains(&object.to_ascii_lowercase()) {
            unknown.insert(handler.clone());
        }
    }
    let present: BTreeSet<String> = generated_handlers
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|name| !present.contains(&name.to_ascii_lowercase()))
        .cloned()
        .collect();
    // Stale demonstration names are only suspicious in the part this compiler
    // emitted; a donor may legitimately use a similar object name.
    let generated_lower = generated.to_ascii_lowercase();
    let stale: Vec<String> = STALE_DEMO_NAMES
        .iter()
        .filter(|name| generated_lower.contains(&name.to_ascii_lowercase()))
        .map(|name| (*name).to_owned())
        .collect();
    Audit {
        handlers,
        duplicate_handlers: duplicate.into_iter().collect(),
        duplicate_declarations: duplicate_declarations.into_iter().collect(),
        unknown_object_handlers: unknown.into_iter().collect(),
        missing_handlers: missing,
        stale_demo_references: stale,
    }
}

fn build_item(device: &Device) -> Result<GameItemEnum> {
    let name = native_name(device.id());
    Ok(match device {
        Device::Flipper {
            side,
            x,
            y,
            length,
            strength,
            ..
        } => {
            if !(20.0..=200.0).contains(length) {
                bail!("flipper length must be between 20 and 200 VPU");
            }
            let (start, end) = match side {
                Side::Left => (121.0, 70.0),
                Side::Right => (59.0, 110.0),
            };
            GameItemEnum::Flipper(Flipper {
                name,
                center: Vertex2D {
                    x: finite(*x, "flipper x")?,
                    y: finite(*y, "flipper y")?,
                },
                base_radius: 21.5,
                end_radius: 13.0,
                flipper_radius_max: 21.5,
                flipper_radius_min: 11.0,
                start_angle: start,
                end_angle: end,
                strength: finite(*strength, "flipper strength")?,
                elasticity: 0.8,
                friction: 0.6,
                mass: 1.0,
                height: 0.0,
                rubber_thickness: Some(7.0),
                rubber_thickness_int: 7,
                rubber_height: Some(19.0),
                rubber_height_int: 19,
                rubber_width: Some(17.0),
                rubber_width_int: 17,
                is_visible: true,
                is_enabled: true,
                ..Default::default()
            })
        }
        Device::Plunger { x, y, stroke, .. } => GameItemEnum::Plunger(Plunger {
            name,
            center: Vertex2D {
                x: finite(*x, "plunger x")?,
                y: finite(*y, "plunger y")?,
            },
            width: 25.0,
            height: 20.0,
            stroke: finite(*stroke, "plunger stroke")?,
            // vpinball's own defaults: PullSpeed 5.0, ReleaseSpeed 80.0. The
            // release speed is proportional to `speed_fire / 100`, so a value
            // near zero leaves a pulled plunger unable to launch a ball.
            speed_pull: 5.0,
            speed_fire: 80.0,
            plunger_type: PlungerType::Modern,
            mech_strength: 85.0,
            auto_plunger: false,
            is_visible: true,
            ..Default::default()
        }),
        Device::Gate {
            x,
            y,
            length,
            height,
            rotation,
            ..
        } => GameItemEnum::Gate(Gate {
            name,
            center: Vertex2D {
                x: finite(*x, "gate x")?,
                y: finite(*y, "gate y")?,
            },
            length: finite(*length, "gate length")?,
            height: finite(*height, "gate height")?,
            rotation: finite(*rotation, "gate rotation")?,
            is_visible: true,
            is_collidable: true,
            show_bracket: true,
            ..Default::default()
        }),
        Device::Trigger { x, y, radius, .. } => GameItemEnum::Trigger(Trigger {
            name,
            center: Vertex2D {
                x: finite(*x, "trigger x")?,
                y: finite(*y, "trigger y")?,
            },
            radius: finite(*radius, "trigger radius")?,
            shape: TriggerShape::None,
            is_visible: false,
            is_enabled: true,
            ..Default::default()
        }),
        Device::Kicker {
            role, x, y, radius, ..
        } => GameItemEnum::Kicker(Kicker {
            name,
            center: Vertex2D {
                x: finite(*x, "kicker x")?,
                y: finite(*y, "kicker y")?,
            },
            radius: finite(*radius, "kicker radius")?,
            kicker_type: match role {
                KickerRole::Release => KickerType::Invisible,
                KickerRole::Drain => KickerType::Hole,
            },
            is_enabled: true,
            ..Default::default()
        }),
        Device::Target {
            x,
            y,
            width,
            height,
            points,
            ..
        } => {
            if *points == 0 {
                bail!("target points must be at least 1");
            }
            GameItemEnum::HitTarget(HitTarget {
                name,
                position: Vertex3D {
                    x: finite(*x, "target x")?,
                    y: finite(*y, "target y")?,
                    z: 0.0,
                },
                size: Vertex3D {
                    x: finite(*width, "target width")?,
                    y: finite(*height, "target height")?,
                    z: 20.0,
                },
                target_type: TargetType::HitTargetRectangle,
                use_hit_event: true,
                is_visible: true,
                is_collidable: true,
                ..Default::default()
            })
        }
        Device::Bumper {
            x,
            y,
            radius,
            force,
            points,
            ..
        } => {
            if *points == 0 {
                bail!("bumper points must be at least 1");
            }
            if !(10.0..=200.0).contains(radius) {
                bail!("bumper radius must be between 10 and 200 VPU");
            }
            GameItemEnum::Bumper(Bumper {
                name,
                center: Vertex2D {
                    x: finite(*x, "bumper x")?,
                    y: finite(*y, "bumper y")?,
                },
                radius: finite(*radius, "bumper radius")?,
                threshold: 1.0,
                force: finite(*force, "bumper force")?,
                height_scale: 90.0,
                hit_event: Some(true),
                is_collidable: Some(true),
                ..Default::default()
            })
        }
        Device::Spinner {
            x,
            y,
            length,
            height,
            rotation,
            points,
            ..
        } => {
            if *points == 0 {
                bail!("spinner points must be at least 1");
            }
            if !(20.0..=200.0).contains(length) {
                bail!("spinner length must be between 20 and 200 VPU");
            }
            GameItemEnum::Spinner(Spinner {
                name,
                center: Vertex2D {
                    x: finite(*x, "spinner x")?,
                    y: finite(*y, "spinner y")?,
                },
                rotation: finite(*rotation, "spinner rotation")?,
                height: finite(*height, "spinner height")?,
                length: finite(*length, "spinner length")?,
                elasticity: 0.3,
                is_visible: true,
                show_bracket: true,
                ..Default::default()
            })
        }
        Device::Ramp {
            points,
            width,
            height_bottom,
            height_top,
            wire,
            ..
        } => {
            let width = finite(*width, "ramp width")?;
            if !(1.0..=1000.0).contains(&width) {
                bail!("ramp width must be between 1 and 1000 VPU");
            }
            let bottom = finite(*height_bottom, "ramp height_bottom")?;
            let top = finite(*height_top, "ramp height_top")?;
            // A wire ramp takes its width and collision shape from the wire
            // spacing fields; keep the requested width in both forms so the
            // compiled geometry and the layout check agree.
            let (width_bottom, width_top, wire_distance_x, wire_distance_y) = if *wire {
                (width, width, width, width)
            } else {
                (width, width, 38.0, 88.0)
            };
            GameItemEnum::Ramp(Ramp {
                name,
                height_bottom: bottom,
                height_top: top,
                width_bottom,
                width_top,
                wire_distance_x,
                wire_distance_y,
                ramp_type: if *wire {
                    RampType::FourWire
                } else {
                    RampType::Flat
                },
                left_wall_height: 30.0,
                right_wall_height: 30.0,
                left_wall_height_visible: 30.0,
                right_wall_height_visible: 30.0,
                is_collidable: true,
                hit_event: Some(false),
                drag_points: path_points(points, "ramp")?,
                ..Default::default()
            })
        }
        Device::Subway {
            points,
            width,
            height,
            ..
        } => {
            let width = finite(*width, "subway width")?;
            if !(1.0..=1000.0).contains(&width) {
                bail!("subway width must be between 1 and 1000 VPU");
            }
            let height = finite(*height, "subway height")?;
            GameItemEnum::Ramp(Ramp {
                name,
                height_bottom: 0.0,
                height_top: height,
                width_bottom: width,
                width_top: width,
                ramp_type: RampType::Flat,
                left_wall_height: 30.0,
                right_wall_height: 30.0,
                left_wall_height_visible: 30.0,
                right_wall_height_visible: 30.0,
                is_collidable: true,
                hit_event: Some(false),
                drag_points: path_points(points, "subway")?,
                ..Default::default()
            })
        }
        Device::Slingshot {
            points,
            height,
            bottom,
            points_awarded,
            elasticity,
            friction,
            force,
            threshold,
            ..
        } => {
            if *points_awarded == 0 {
                bail!("slingshot points must be at least 1");
            }
            let elasticity = elasticity.unwrap_or(0.8);
            let friction = friction.unwrap_or(0.3);
            let force = force.unwrap_or(80.0);
            let threshold = threshold.unwrap_or(0.0);
            if !(0.0..=2.0).contains(&elasticity) {
                bail!("slingshot elasticity must be between 0 and 2");
            }
            if !(0.0..=1.0).contains(&friction) {
                bail!("slingshot friction must be between 0 and 1");
            }
            if !(1.0..=300.0).contains(&force) {
                bail!("slingshot force must be between 1 and 300");
            }
            if !(0.0..=100.0).contains(&threshold) {
                bail!("slingshot threshold must be between 0 and 100");
            }
            let mut drag = drag_points(points, "slingshot")?;
            for point in &mut drag {
                point.is_slingshot = Some(true);
            }
            GameItemEnum::Wall(Wall {
                name,
                height_bottom: finite(bottom.unwrap_or(0.0), "slingshot bottom")?,
                height_top: finite(*height, "slingshot height")?,
                is_top_bottom_visible: true,
                is_collidable: true,
                elasticity,
                friction,
                slingshot_force: force,
                slingshot_threshold: threshold,
                drag_points: drag,
                ..Default::default()
            })
        }
        Device::DropTarget {
            x,
            y,
            width,
            height,
            points,
            ..
        } => {
            if *points == 0 {
                bail!("drop target points must be at least 1");
            }
            if !(*width > 0.0 && *width <= 1000.0) {
                bail!("drop target width must be between 1 and 1000 VPU");
            }
            if !(*height > 0.0 && *height <= 1000.0) {
                bail!("drop target height must be between 1 and 1000 VPU");
            }
            GameItemEnum::HitTarget(HitTarget {
                name,
                position: Vertex3D {
                    x: finite(*x, "drop target x")?,
                    y: finite(*y, "drop target y")?,
                    z: 0.0,
                },
                size: Vertex3D {
                    x: finite(*width, "drop target width")?,
                    y: finite(*height, "drop target height")?,
                    z: 20.0,
                },
                target_type: TargetType::DropTargetSimple,
                use_hit_event: true,
                is_visible: true,
                is_collidable: true,
                ..Default::default()
            })
        }
        Device::TargetBank { .. } => {
            bail!("target bank is expanded into its individual targets by build_items")
        }
        Device::Rollover {
            x,
            y,
            radius,
            points,
            ..
        } => {
            if *points == 0 {
                bail!("rollover points must be at least 1");
            }
            let radius = finite(*radius, "rollover radius")?;
            if !(1.0..=500.0).contains(&radius) {
                bail!("rollover radius must be between 1 and 500 VPU");
            }
            let x = finite(*x, "rollover x")?;
            let y = finite(*y, "rollover y")?;
            // A non-Star/Button trigger takes its hit geometry from the drag
            // points, not `radius`, so emit an explicit circular polygon.
            let mut drag = Vec::with_capacity(12);
            for index in 0..12 {
                let angle = std::f32::consts::TAU * index as f32 / 12.0;
                drag.push(DragPoint {
                    x: x + radius * angle.cos(),
                    y: y + radius * angle.sin(),
                    ..Default::default()
                });
            }
            GameItemEnum::Trigger(Trigger {
                name,
                center: Vertex2D { x, y },
                radius,
                shape: TriggerShape::None,
                drag_points: drag,
                is_visible: false,
                is_enabled: true,
                ..Default::default()
            })
        }
        Device::Light {
            x,
            y,
            radius,
            intensity,
            state_group,
            color,
            ..
        } => {
            validate_state_group(state_group)?;
            let radius = finite(*radius, "light radius")?;
            if !(1.0..=1000.0).contains(&radius) {
                bail!("light radius must be between 1 and 1000 VPU");
            }
            let intensity = finite(*intensity, "light intensity")?;
            if !(0.0..=20.0).contains(&intensity) {
                bail!("light intensity must be between 0 and 20");
            }
            let x = finite(*x, "light x")?;
            let y = finite(*y, "light y")?;
            let mut drag = Vec::with_capacity(12);
            for index in 0..12 {
                let angle = std::f32::consts::TAU * index as f32 / 12.0;
                drag.push(DragPoint {
                    x: x + radius * angle.cos(),
                    y: y + radius * angle.sin(),
                    ..Default::default()
                });
            }
            let mut light = Light::default();
            light.name = name;
            light.center = Vertex2D { x, y };
            light.falloff_radius = radius;
            light.falloff_power = 2.0;
            light.intensity = intensity;
            light.state_u32 = 1;
            light.color = light_color(*color, [255, 169, 87]);
            light.color2 = light.color;
            light.drag_points = drag;
            GameItemEnum::Light(light)
        }
        Device::LaneInsert {
            x,
            y,
            radius,
            intensity,
            state_group,
            color,
            ..
        } => {
            validate_state_group(state_group)?;
            let radius = finite(*radius, "lane insert radius")?;
            if !(1.0..=200.0).contains(&radius) {
                bail!("lane insert radius must be between 1 and 200 VPU");
            }
            let intensity = finite(*intensity, "lane insert intensity")?;
            if !(0.0..=20.0).contains(&intensity) {
                bail!("lane insert intensity must be between 0 and 20");
            }
            let x = finite(*x, "lane insert x")?;
            let y = finite(*y, "lane insert y")?;
            let mut drag = Vec::with_capacity(12);
            for index in 0..12 {
                let angle = std::f32::consts::TAU * index as f32 / 12.0;
                drag.push(DragPoint {
                    x: x + radius * angle.cos(),
                    y: y + radius * angle.sin(),
                    ..Default::default()
                });
            }
            let mut light = Light::default();
            light.name = name;
            light.center = Vertex2D { x, y };
            light.falloff_radius = radius;
            light.falloff_power = 2.0;
            light.intensity = intensity;
            light.state_u32 = 1;
            light.color = light_color(*color, [255, 169, 87]);
            light.color2 = light.color;
            light.drag_points = drag;
            GameItemEnum::Light(light)
        }
        Device::Flasher {
            x,
            y,
            radius,
            height,
            state_group,
            color,
            ..
        } => {
            validate_state_group(state_group)?;
            let radius = finite(*radius, "flasher radius")?;
            if !(1.0..=500.0).contains(&radius) {
                bail!("flasher radius must be between 1 and 500 VPU");
            }
            let height = finite(*height, "flasher height")?;
            if !(0.0..=1000.0).contains(&height) {
                bail!("flasher height must be between 0 and 1000 VPU");
            }
            let x = finite(*x, "flasher x")?;
            let y = finite(*y, "flasher y")?;
            let mut drag = Vec::with_capacity(12);
            for index in 0..12 {
                let angle = std::f32::consts::TAU * index as f32 / 12.0;
                drag.push(DragPoint {
                    x: x + radius * angle.cos(),
                    y: y + radius * angle.sin(),
                    ..Default::default()
                });
            }
            GameItemEnum::Flasher(Flasher {
                name,
                height,
                color: light_color(*color, [255, 255, 255]),
                alpha: 100,
                is_visible: true,
                drag_points: drag,
                ..Default::default()
            })
        }
        Device::GiGroup { .. } => {
            bail!("gi group is expanded into its individual lights by build_items")
        }
        Device::Trough { x, y, radius, .. } => {
            let radius = finite(*radius, "trough radius")?;
            if !(1.0..=200.0).contains(&radius) {
                bail!("trough radius must be between 1 and 200 VPU");
            }
            GameItemEnum::Kicker(Kicker {
                name,
                center: Vertex2D {
                    x: finite(*x, "trough x")?,
                    y: finite(*y, "trough y")?,
                },
                radius,
                kicker_type: KickerType::Hole,
                is_enabled: true,
                ..Default::default()
            })
        }
        Device::Rubber {
            points,
            height,
            bottom,
            slingshot,
            kick_force,
            threshold,
            points_awarded,
            ..
        } => {
            if *slingshot {
                if *points_awarded == 0 {
                    bail!("slingshot rubber points_awarded must be at least 1");
                }
                let force = kick_force.unwrap_or(80.0);
                let threshold = threshold.unwrap_or(0.0);
                if !(1.0..=300.0).contains(&force) {
                    bail!("rubber slingshot kick_force must be between 1 and 300");
                }
                if !(0.0..=100.0).contains(&threshold) {
                    bail!("rubber slingshot threshold must be between 0 and 100");
                }
                let mut drag = drag_points(points, "rubber")?;
                for point in &mut drag {
                    point.is_slingshot = Some(true);
                }
                GameItemEnum::Wall(Wall {
                    name,
                    height_bottom: finite(bottom.unwrap_or(0.0), "rubber bottom")?,
                    height_top: finite(*height, "rubber height")?,
                    is_top_bottom_visible: true,
                    is_collidable: true,
                    elasticity: 0.8,
                    friction: 0.3,
                    slingshot_force: force,
                    slingshot_threshold: threshold,
                    drag_points: drag,
                    ..Default::default()
                })
            } else {
                if kick_force.is_some() || threshold.is_some() || *points_awarded > 0 {
                    bail!(
                        "rubber kick_force, threshold and points_awarded require slingshot: true"
                    );
                }
                GameItemEnum::Rubber(Rubber {
                    name,
                    height: finite(*height, "rubber height")?,
                    thickness: 7,
                    hit_event: true,
                    elasticity: 0.85,
                    friction: 0.6,
                    is_visible: true,
                    is_collidable: true,
                    drag_points: drag_points(points, "rubber")?,
                    ..Default::default()
                })
            }
        }
        Device::Wall { points, height, .. } => GameItemEnum::Wall(Wall {
            name,
            height_bottom: 0.0,
            height_top: finite(*height, "wall height")?,
            is_top_bottom_visible: true,
            is_collidable: true,
            elasticity: 0.3,
            friction: 0.3,
            drag_points: drag_points(points, "wall")?,
            ..Default::default()
        }),
    })
}

/// One device may emit more than one native item: a subway is its lane ramp
/// plus the invisible exit kicker at the end of the path.
fn build_items(device: &Device) -> Result<Vec<GameItemEnum>> {
    if let Device::GiGroup {
        id,
        x,
        y,
        count,
        spacing,
        radius,
        intensity,
        state_group,
        color,
    } = device
    {
        validate_state_group(state_group)?;
        validate_gi_group(*count, *spacing, *radius, *intensity)?;
        let x = finite(*x, "gi group x")?;
        let y = finite(*y, "gi group y")?;
        let spacing = finite(*spacing, "gi group spacing")?;
        let radius = finite(*radius, "gi group radius")?;
        let intensity = finite(*intensity, "gi group intensity")?;
        let mut lights = Vec::with_capacity(*count as usize);
        for (index, name) in gi_group_names(id, *count).into_iter().enumerate() {
            let cx = x + spacing * index as f32;
            let mut drag = Vec::with_capacity(12);
            for step in 0..12 {
                let angle = std::f32::consts::TAU * step as f32 / 12.0;
                drag.push(DragPoint {
                    x: cx + radius * angle.cos(),
                    y: y + radius * angle.sin(),
                    ..Default::default()
                });
            }
            let mut light = Light::default();
            light.name = name;
            light.center = Vertex2D { x: cx, y };
            light.falloff_radius = radius;
            light.falloff_power = 2.0;
            light.intensity = intensity;
            light.state_u32 = 1;
            light.color = light_color(*color, [255, 169, 87]);
            light.color2 = light.color;
            light.drag_points = drag;
            lights.push(GameItemEnum::Light(light));
        }
        return Ok(lights);
    }
    if let Device::TargetBank {
        id,
        x,
        y,
        width,
        height,
        count,
        spacing,
        points,
    } = device
    {
        validate_target_bank(*count, *width, *height, *spacing, *points)?;
        let x = finite(*x, "target bank x")?;
        let y = finite(*y, "target bank y")?;
        let width = finite(*width, "target bank width")?;
        let height = finite(*height, "target bank height")?;
        let spacing = finite(*spacing, "target bank spacing")?;
        let mut bank = Vec::with_capacity(*count as usize);
        for (index, name) in target_bank_names(id, *count).into_iter().enumerate() {
            bank.push(GameItemEnum::HitTarget(HitTarget {
                name,
                position: Vertex3D {
                    x: x + spacing * index as f32,
                    y,
                    z: 0.0,
                },
                size: Vertex3D {
                    x: width,
                    y: height,
                    z: 20.0,
                },
                target_type: TargetType::DropTargetSimple,
                use_hit_event: true,
                is_visible: true,
                is_collidable: true,
                ..Default::default()
            }));
        }
        return Ok(bank);
    }
    let mut items = vec![build_item(device)?];
    if let Device::Subway {
        id,
        points,
        exit_angle,
        exit_speed,
        ..
    } = device
    {
        let exit = points
            .last()
            .copied()
            .context("subway path needs at least one point")?;
        let angle = finite(*exit_angle, "subway exit angle")?;
        let speed = finite(*exit_speed, "subway exit speed")?;
        if !(1.0..=500.0).contains(&speed) {
            bail!("subway exit speed must be between 1 and 500 VPU");
        }
        items.push(GameItemEnum::Kicker(Kicker {
            name: subway_exit_name(id),
            center: Vertex2D {
                x: finite(exit[0], "subway exit x")?,
                y: finite(exit[1], "subway exit y")?,
            },
            radius: 18.0,
            kicker_type: KickerType::Invisible,
            // Sit the kicker on the subway ramp surface at its exit height so
            // an elevated subway ball can enter it.
            surface: native_name(id),
            orientation: angle,
            is_enabled: true,
            ..Default::default()
        }));
    }
    Ok(items)
}

struct Roles {
    left: String,
    right: String,
    plunger: String,
    release: String,
    drains: Vec<String>,
    target: String,
    target_points: u32,
    trigger: String,
    bumpers: Vec<(String, u32)>,
    spinners: Vec<(String, u32)>,
    subways: Vec<(String, u32, f32, f32, String)>,
    slingshots: Vec<(String, u32)>,
    rollovers: Vec<(String, u32)>,
    target_banks: Vec<(String, u32)>,
}

fn resolve_roles(devices: &[Device]) -> Result<Roles> {
    // (native name, device id) for each single-role slot.
    type Claim = Option<(String, String)>;
    let (mut left, mut right, mut plunger, mut release, mut trigger): (
        Claim,
        Claim,
        Claim,
        Claim,
        Claim,
    ) = (None, None, None, None, None);
    let mut drains: Vec<String> = Vec::new();
    let (mut target, mut points): (Claim, Option<u32>) = (None, None);
    let claim = |slot: &mut Claim, role: &str, device: &Device| -> Result<()> {
        if let Some((_, first)) = slot {
            bail!(
                "the strip accepts one {role}; '{first}' and '{}' both claim it",
                device.id()
            );
        }
        *slot = Some((native_name(device.id()), device.id().to_owned()));
        Ok(())
    };
    let mut bumpers = Vec::new();
    let mut spinners = Vec::new();
    let mut subways = Vec::new();
    let mut slingshots = Vec::new();
    let mut rollovers = Vec::new();
    let mut target_banks = Vec::new();
    for device in devices {
        match device {
            Device::Flipper { side, .. } => match side {
                Side::Left => claim(&mut left, "left flipper", device)?,
                Side::Right => claim(&mut right, "right flipper", device)?,
            },
            Device::Plunger { .. } => claim(&mut plunger, "plunger", device)?,
            Device::Kicker { role, .. } => match role {
                KickerRole::Release => claim(&mut release, "ball release kicker", device)?,
                KickerRole::Drain => drains.push(native_name(device.id())),
            },
            Device::Trough { .. } => drains.push(native_name(device.id())),
            Device::Trigger { .. } => claim(&mut trigger, "lane trigger", device)?,
            Device::Target { points: value, .. } => {
                claim(&mut target, "scoring target", device)?;
                points = Some(*value);
            }
            Device::Bumper {
                id, points: value, ..
            } => bumpers.push((native_name(id), *value)),
            Device::Spinner {
                id, points: value, ..
            } => spinners.push((native_name(id), *value)),
            Device::Slingshot {
                id, points_awarded, ..
            } => slingshots.push((native_name(id), *points_awarded)),
            Device::Rubber {
                id,
                slingshot: true,
                points_awarded,
                ..
            } => slingshots.push((native_name(id), *points_awarded)),
            Device::DropTarget {
                id, points: value, ..
            }
            | Device::Rollover {
                id, points: value, ..
            } => rollovers.push((native_name(id), *value)),
            Device::TargetBank {
                id,
                x,
                y,
                width,
                height,
                count,
                spacing,
                points: value,
            } => {
                let _ = (x, y);
                validate_target_bank(*count, *width, *height, *spacing, *value)?;
                for name in target_bank_names(id, *count) {
                    target_banks.push((name, *value));
                }
            }
            Device::Subway {
                id,
                exit_angle,
                exit_speed,
                points_awarded,
                ..
            } => subways.push((
                subway_exit_name(id),
                *points_awarded,
                *exit_angle,
                *exit_speed,
                id.clone(),
            )),
            _ => {}
        }
    }
    let mut missing = Vec::new();
    if left.is_none() {
        missing.push("left flipper");
    }
    if right.is_none() {
        missing.push("right flipper");
    }
    if plunger.is_none() {
        missing.push("plunger");
    }
    if release.is_none() {
        missing.push("ball release kicker");
    }
    if drains.is_empty() {
        missing.push("drain kicker");
    }
    if target.is_none() {
        missing.push("scoring target");
    }
    if trigger.is_none() {
        missing.push("lane trigger");
    }
    if !devices.iter().any(|d| matches!(d, Device::Rubber { .. })) {
        missing.push("rubber");
    }
    if !devices.iter().any(|d| matches!(d, Device::Gate { .. })) {
        missing.push("one-way gate");
    }
    if !missing.is_empty() {
        bail!(
            "the strip needs the complete ball path; missing: {}",
            missing.join(", ")
        );
    }
    // A released ball rolls down the shooter lane onto the plunger, so a ball
    // release below the plunger can never be launched: the ball settles below
    // the plunger and the plunge does nothing.
    let plunger_y = devices.iter().find_map(|device| match device {
        Device::Plunger { y, .. } => Some(*y),
        _ => None,
    });
    let release_y = devices.iter().find_map(|device| match device {
        Device::Kicker {
            role: KickerRole::Release,
            id,
            y,
            ..
        } => Some((id.as_str(), *y)),
        _ => None,
    });
    if let (Some(plunger_y), Some((release_id, release_y))) = (plunger_y, release_y)
        && release_y >= plunger_y
    {
        bail!(
            "the ball release kicker '{release_id}' sits at y = {release_y}, which is not above the plunger at y = {plunger_y}; \
             a released ball rolls onto the plunger and can never reach a release below it"
        );
    }
    let name = |slot: Claim| slot.map(|(name, _)| name).unwrap_or_default();
    Ok(Roles {
        left: name(left),
        right: name(right),
        plunger: name(plunger),
        release: name(release),
        drains,
        target: name(target),
        target_points: points.unwrap_or(0),
        trigger: name(trigger),
        bumpers,
        spinners,
        subways,
        slingshots,
        rollovers,
        target_banks,
    })
}

/// Globals used by the generated strip. The `Strip` prefix keeps them clear of
/// a donor script's own globals, and `Option Explicit` is only emitted when no
/// donor script already declares it.
const GLOBALS: [&str; 5] = [
    "StripScore",
    "StripBallsRemaining",
    "StripBallActive",
    "StripCurrentBall",
    "StripGameActive",
];

fn required_handlers(roles: &Roles, names: &LifecycleNames) -> Vec<String> {
    let mut handlers = vec![
        names.init.clone(),
        names.key_down.clone(),
        names.key_up.clone(),
        "ReleaseBall".to_owned(),
        format!("{}_Hit", roles.release),
        format!("{}_Hit", roles.target),
        format!("{}_Hit", roles.trigger),
    ];
    for drain in &roles.drains {
        handlers.push(format!("{drain}_Hit"));
    }
    for (name, _) in &roles.bumpers {
        handlers.push(format!("{name}_Hit"));
    }
    for (name, _) in &roles.spinners {
        handlers.push(format!("{name}_Spin"));
    }
    for (name, ..) in &roles.subways {
        handlers.push(format!("{name}_Hit"));
    }
    for (name, _) in &roles.slingshots {
        handlers.push(format!("{name}_Slingshot"));
    }
    for (name, _) in &roles.rollovers {
        handlers.push(format!("{name}_Hit"));
    }
    for (name, _) in &roles.target_banks {
        handlers.push(format!("{name}_Hit"));
    }
    handlers
}

fn generate_script(
    roles: &Roles,
    balls: u32,
    names: &LifecycleNames,
    donor_present: bool,
) -> String {
    let mut script = String::new();
    script.push_str(
        "' Generated by vpx-mcp design compiler. Original, ROM-free strip control.\r\n\
         ' Ball lifecycle, scoring and input handlers are kept separate.\r\n",
    );
    if !donor_present {
        script.push_str("Option Explicit\r\n");
    }
    script.push_str("\r\n");
    for name in GLOBALS {
        script.push_str(&format!("Dim {name}\r\n"));
    }
    script.push_str(&format!(
        "\r\nSub {}()\r\n\
         \x20   StripScore = 0\r\n",
        names.init
    ));
    script.push_str(&format!("    StripBallsRemaining = {balls}\r\n"));
    script.push_str(
        "    StripBallActive = False\r\n\
         \x20   StripGameActive = True\r\n\
         \x20   ReleaseBall\r\n\
         End Sub\r\n\r\n\
         ' Ball lifecycle: one release per ball, one next ball after each drain.\r\n\
         Sub ReleaseBall()\r\n\
         \x20   If StripBallActive Then Exit Sub\r\n\
         \x20   If StripBallsRemaining <= 0 Then\r\n\
         \x20       StripGameActive = False\r\n\
         \x20       Exit Sub\r\n\
         \x20   End If\r\n\
         \x20   StripBallActive = True\r\n",
    );
    script.push_str(&format!(
        "    ' The kicker is switched off right after the kick: a kicker captures any\r\n\
         \x20   ' ball that enters it, so leaving it on would hold the ball when it rolls\r\n\
         \x20   ' back down the lane instead of letting it rest against the plunger.\r\n\
         \x20   {release}.Enabled = True\r\n\
         \x20   Set StripCurrentBall = {release}.CreateBall()\r\n\
         \x20   {release}.Kick 0, 25\r\n\
         \x20   {release}.Enabled = False\r\n\
         End Sub\r\n\r\n",
        release = roles.release
    ));
    script.push_str(&format!(
        "Sub {}_Hit()\r\n\
         \x20   ' The release kicker holds the new ball; it never scores.\r\n\
         End Sub\r\n\r\n",
        roles.release
    ));
    for drain in &roles.drains {
        script.push_str(&format!(
            "Sub {drain}_Hit()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripBallActive = False\r\n\
             \x20   {drain}.DestroyBall\r\n\
             \x20   StripBallsRemaining = StripBallsRemaining - 1\r\n\
             \x20   ReleaseBall\r\n\
             End Sub\r\n\r\n"
        ));
    }
    script.push_str(&format!(
        "' Scoring: exactly one handler per intended hit.\r\n\
         Sub {}_Hit()\r\n\
         \x20   If Not StripBallActive Then Exit Sub\r\n\
         \x20   StripScore = StripScore + {}\r\n\
         End Sub\r\n\r\n",
        roles.target, roles.target_points
    ));
    script.push_str(&format!(
        "Sub {}_Hit()\r\n\
         \x20   ' Shooter lane sensor; occupancy only.\r\n\
         End Sub\r\n\r\n",
        roles.trigger
    ));
    for (name, points) in &roles.bumpers {
        script.push_str(&format!(
            "Sub {name}_Hit()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    for (name, points) in &roles.spinners {
        script.push_str(&format!(
            "Sub {name}_Spin()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    for (name, points) in &roles.slingshots {
        script.push_str(&format!(
            "Sub {name}_Slingshot()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    for (name, points) in &roles.rollovers {
        script.push_str(&format!(
            "Sub {name}_Hit()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    for (name, points) in &roles.target_banks {
        script.push_str(&format!(
            "Sub {name}_Hit()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    for (name, points, angle, speed, _) in &roles.subways {
        script.push_str(&format!(
            "Sub {name}_Hit()\r\n\
             \x20   If Not StripBallActive Then Exit Sub\r\n\
             \x20   StripScore = StripScore + {points}\r\n\
             \x20   {name}.Kick {angle}, {speed}\r\n\
             End Sub\r\n\r\n"
        ));
    }
    script.push_str(&format!(
        "Sub {}(ByVal KeyCode)\r\n\
         \x20   If KeyCode = LeftFlipperKey Then {}.RotateToEnd\r\n\
         \x20   If KeyCode = RightFlipperKey Then {}.RotateToEnd\r\n\
         \x20   If KeyCode = PlungerKey Then {}.PullBack\r\n\
         End Sub\r\n\r\n\
         Sub {}(ByVal KeyCode)\r\n\
         \x20   If KeyCode = LeftFlipperKey Then {}.RotateToStart\r\n\
         \x20   If KeyCode = RightFlipperKey Then {}.RotateToStart\r\n\
         \x20   If KeyCode = PlungerKey Then {}.Fire\r\n\
         End Sub\r\n",
        names.key_down,
        roles.left,
        roles.right,
        roles.plunger,
        names.key_up,
        roles.left,
        roles.right,
        roles.plunger
    ));
    script
}

/// Emits the strip into `table`: native items, collections and the script.
/// A donor script, when present, is kept in front as the physics and sound
/// module host.
pub fn apply(
    table: &mut VPX,
    devices: &[Device],
    balls: u32,
    donor_script: Option<&str>,
) -> Result<StripReport> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_names = BTreeSet::new();
    let mut seen_state_groups: BTreeMap<String, String> = BTreeMap::new();
    for device in devices {
        let id = device.id().trim();
        if id.is_empty() || id.len() > 64 {
            bail!("device ids must contain 1 to 64 characters");
        }
        if !seen_ids.insert(id.to_ascii_lowercase()) {
            bail!("duplicate device id '{id}'");
        }
        let name = native_name(id);
        if !seen_names.insert(name.to_ascii_lowercase()) {
            bail!("device id '{id}' collides with another native object name '{name}'");
        }
        if matches!(device, Device::Subway { .. }) {
            let exit = subway_exit_name(id);
            if !seen_names.insert(exit.to_ascii_lowercase()) {
                bail!("device id '{id}' collides with another native object name '{exit}'");
            }
        }
        if let Device::TargetBank {
            width,
            height,
            count,
            spacing,
            points,
            ..
        } = device
        {
            validate_target_bank(*count, *width, *height, *spacing, *points)?;
            for target in target_bank_names(id, *count) {
                if !seen_names.insert(target.to_ascii_lowercase()) {
                    bail!("device id '{id}' collides with another native object name '{target}'");
                }
            }
        }
        if let Device::GiGroup {
            count,
            spacing,
            radius,
            intensity,
            ..
        } = device
        {
            validate_gi_group(*count, *spacing, *radius, *intensity)?;
            for light in gi_group_names(id, *count) {
                if !seen_names.insert(light.to_ascii_lowercase()) {
                    bail!("device id '{id}' collides with another native object name '{light}'");
                }
            }
        }
        let group = match device {
            Device::Light { state_group, .. }
            | Device::LaneInsert { state_group, .. }
            | Device::Flasher { state_group, .. }
            | Device::GiGroup { state_group, .. } => state_group,
            _ => &None,
        };
        validate_state_group(group)?;
        if let Some(group) = group {
            let key = group.to_ascii_lowercase();
            if let Some(existing) = seen_state_groups.get(&key) {
                if existing != group {
                    bail!("state_group '{group}' conflicts case-insensitively with '{existing}'");
                }
            } else {
                seen_state_groups.insert(key, group.clone());
            }
        }
    }
    let roles = resolve_roles(devices)?;
    let mut items = Vec::with_capacity(devices.len());
    let mut item_counts = Vec::with_capacity(devices.len());
    for device in devices {
        let built = build_items(device)?;
        item_counts.push(built.len());
        items.extend(built);
    }
    let donor = donor_script.unwrap_or_default();
    let donor_present = !donor.trim().is_empty();
    // A donor that owns the table lifecycle keeps it: the strip then exposes
    // its own entry points and the donor handlers forward to them.
    let names = if donor_present {
        LifecycleNames {
            init: if defines_handler(donor, "Table1_Init") {
                "StripInit".into()
            } else {
                "Table1_Init".into()
            },
            key_down: if defines_handler(donor, "Table1_KeyDown") {
                "StripKeyDown".into()
            } else {
                "Table1_KeyDown".into()
            },
            key_up: if defines_handler(donor, "Table1_KeyUp") {
                "StripKeyUp".into()
            } else {
                "Table1_KeyUp".into()
            },
        }
    } else {
        LifecycleNames::standalone()
    };
    let generated = generate_script(&roles, balls, &names, donor_present);
    let (donor_text, hooked) = if donor_present {
        hook_donor(donor.trim_end(), &names)?
    } else {
        (String::new(), Vec::new())
    };
    let script = if donor_present {
        format!("{donor_text}\r\n\r\n{generated}")
    } else {
        generated.clone()
    };
    let lifecycle = Lifecycle {
        mode: if donor_present {
            "donor_hooked"
        } else {
            "standalone"
        },
        init: names.init.clone(),
        key_down: names.key_down.clone(),
        key_up: names.key_up.clone(),
        hooked,
    };
    let object_names: Vec<String> = items.iter().map(|item| item.name().to_owned()).collect();
    let required = required_handlers(&roles, &names);
    let audit = audit(&object_names, &required, &generated, &donor_text);
    if !audit.duplicate_handlers.is_empty() {
        bail!(
            "duplicate handlers between the donor script and the generated strip: {:?}",
            audit.duplicate_handlers
        );
    }
    if !audit.duplicate_declarations.is_empty() {
        bail!(
            "duplicate declarations between the donor script and the generated strip: {:?}",
            audit.duplicate_declarations
        );
    }
    if !audit.unknown_object_handlers.is_empty() {
        bail!(
            "handlers reference objects that are not part of this strip: {:?}",
            audit.unknown_object_handlers
        );
    }
    if !audit.stale_demo_references.is_empty() {
        bail!(
            "stale demonstration references found: {:?}",
            audit.stale_demo_references
        );
    }
    if !audit.missing_handlers.is_empty() {
        bail!("missing handlers: {:?}", audit.missing_handlers);
    }
    if !audit.clean() {
        bail!("the generated strip script did not pass its audit");
    }

    let mut devices_report = Vec::new();
    let mut switch_names = Vec::new();
    let mut flipper_names = Vec::new();
    let mut lamp_names = Vec::new();
    let mut flasher_names = Vec::new();
    let mut mechanism_names = Vec::new();
    let mut state_groups: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut items_iter = items.into_iter();
    for (device, count) in devices.iter().zip(item_counts) {
        let index = table.gameitems.len();
        let own_items: Vec<GameItemEnum> = items_iter.by_ref().take(count).collect();
        let name = own_items
            .first()
            .map(|item| item.name().to_owned())
            .unwrap_or_default();
        let mut handlers = Vec::new();
        match device {
            Device::Flipper { side, .. } => {
                flipper_names.push(name.clone());
                let _ = side;
            }
            Device::Plunger { .. }
            | Device::Gate { .. }
            | Device::Wall { .. }
            | Device::Ramp { .. } => mechanism_names.push(name.clone()),
            Device::Rubber { slingshot, .. } => {
                if *slingshot {
                    handlers.push(format!("{name}_Slingshot"));
                    switch_names.push(name.clone());
                }
                mechanism_names.push(name.clone());
            }
            Device::Bumper { .. } => {
                handlers.push(format!("{name}_Hit"));
                switch_names.push(name.clone());
                mechanism_names.push(name.clone());
            }
            Device::Spinner { .. } => {
                handlers.push(format!("{name}_Spin"));
                switch_names.push(name.clone());
                mechanism_names.push(name.clone());
            }
            Device::Slingshot { .. } => {
                handlers.push(format!("{name}_Slingshot"));
                switch_names.push(name.clone());
                mechanism_names.push(name.clone());
            }
            Device::DropTarget { .. } | Device::Rollover { .. } => {
                handlers.push(format!("{name}_Hit"));
                switch_names.push(name.clone());
                mechanism_names.push(name.clone());
            }
            Device::TargetBank { .. } => {
                for item in &own_items {
                    let item_name = item.name().to_owned();
                    handlers.push(format!("{item_name}_Hit"));
                    switch_names.push(item_name);
                }
                mechanism_names.push(name.clone());
            }
            Device::Subway { .. } => {
                mechanism_names.push(name.clone());
                if let Some(exit) = own_items.iter().find(|item| item.name() != name) {
                    let exit_name = exit.name().to_owned();
                    handlers.push(format!("{exit_name}_Hit"));
                    switch_names.push(exit_name);
                }
            }
            Device::Light { state_group, .. } | Device::LaneInsert { state_group, .. } => {
                lamp_names.push(name.clone());
                if let Some(group) = state_group {
                    state_groups
                        .entry(group.clone())
                        .or_default()
                        .push(name.clone());
                }
            }
            Device::Flasher { state_group, .. } => {
                flasher_names.push(name.clone());
                if let Some(group) = state_group {
                    state_groups
                        .entry(group.clone())
                        .or_default()
                        .push(name.clone());
                }
            }
            Device::GiGroup { state_group, .. } => {
                for item in &own_items {
                    let item_name = item.name().to_owned();
                    if let Some(group) = state_group {
                        state_groups
                            .entry(group.clone())
                            .or_default()
                            .push(item_name.clone());
                    }
                    lamp_names.push(item_name);
                }
            }
            Device::Trough { .. } => {
                handlers.push(format!("{name}_Hit"));
                switch_names.push(name.clone());
                mechanism_names.push(name.clone());
            }
            Device::Trigger { .. } | Device::Kicker { .. } | Device::Target { .. } => {
                handlers.push(format!("{name}_Hit"));
                switch_names.push(name.clone());
            }
        }
        for item in own_items {
            table.gameitems.push(item);
        }
        devices_report.push(DeviceReport {
            id: device.id().to_owned(),
            native_name: name,
            kind: device.kind(),
            native_index: index,
            handlers,
        });
    }
    let mut collections = Vec::new();
    for (group, items) in state_groups {
        let collection_name = state_group_collection(&group);
        table.collections.push(Collection {
            name: collection_name.clone(),
            items,
            fire_events: false,
            stop_single_events: false,
            group_elements: false,
        });
        collections.push(collection_name);
    }
    for (name, items, fire_events) in [
        ("Flippers", flipper_names, false),
        ("Switches", switch_names, true),
        ("Lamps", lamp_names, false),
        ("Flashers", flasher_names, false),
        ("Mechanisms", mechanism_names, false),
    ] {
        if items.is_empty() {
            continue;
        }
        table.collections.push(Collection {
            name: name.to_owned(),
            items,
            fire_events,
            stop_single_events: false,
            group_elements: false,
        });
        collections.push(name.to_owned());
    }
    table.gamedata.gameitems_size = table.gameitems.len() as u32;
    table.set_script(script.clone());
    Ok(StripReport {
        devices: devices_report,
        collections,
        script_bytes: script.len(),
        script_sha256: crate::change_plan::sha(script.as_bytes()),
        donor_script_bytes: donor.len(),
        audit,
        lifecycle,
    })
}

/// Rebuilds the strip report from an existing candidate without writing.
///
/// Used when a compile is idempotent: the reopened table already carries the
/// items, collections and script, so the report stays consistent with the run
/// that produced them.
pub fn report_existing(table: &VPX, devices: &[Device], balls: u32) -> Result<StripReport> {
    let roles = resolve_roles(devices)?;
    let script = table.gamedata.code.string.clone();
    let lower = script.to_ascii_lowercase();
    let hardware_names: Vec<String> = table
        .gameitems
        .iter()
        .map(|item| item.name().to_owned())
        .collect();
    // The stored script tells which lifecycle shape the run used.
    let (names, mode) = if lower.contains("sub stripinit") {
        (
            LifecycleNames {
                init: "StripInit".into(),
                key_down: "StripKeyDown".into(),
                key_up: "StripKeyUp".into(),
            },
            "donor_hooked",
        )
    } else {
        (LifecycleNames::standalone(), "standalone")
    };
    let required = required_handlers(&roles, &names);
    let standalone = generate_script(&roles, balls, &LifecycleNames::standalone(), false);
    let hooked = generate_script(&roles, balls, &names, true);
    let (generated, donor_script_bytes) = if script == standalone {
        (script.as_str(), 0)
    } else if script.ends_with(&hooked) {
        (
            &script[script.len() - hooked.len()..],
            script.len().saturating_sub(hooked.len()).saturating_sub(4),
        )
    } else {
        (script.as_str(), 0)
    };
    let donor_text = if donor_script_bytes > 0 {
        &script[..script.len() - generated.len()]
    } else {
        ""
    };
    let audit = audit(&hardware_names, &required, generated, donor_text);
    let mut hooked_handlers = Vec::new();
    for handler in ["Table1_Init", "Table1_KeyDown", "Table1_KeyUp"] {
        let forwarding = if handler == "Table1_Init" {
            names.init.as_str()
        } else {
            names.key_down.as_str()
        };
        if lower.contains(&format!("    {}", forwarding.to_ascii_lowercase()))
            && !forwarding.eq_ignore_ascii_case(handler)
        {
            hooked_handlers.push(handler.to_owned());
        }
    }
    let mut devices_report = Vec::new();
    for device in devices {
        let name = match device {
            Device::GiGroup {
                id,
                count,
                spacing,
                radius,
                intensity,
                ..
            } => {
                validate_gi_group(*count, *spacing, *radius, *intensity)?;
                gi_group_names(id, *count)
                    .first()
                    .cloned()
                    .unwrap_or_else(|| native_name(id))
            }
            Device::TargetBank {
                id,
                width,
                height,
                count,
                spacing,
                points,
                ..
            } => {
                validate_target_bank(*count, *width, *height, *spacing, *points)?;
                target_bank_names(id, *count)
                    .first()
                    .cloned()
                    .unwrap_or_else(|| native_name(id))
            }
            _ => native_name(device.id()),
        };
        let index = table
            .gameitems
            .iter()
            .position(|item| item.name().eq_ignore_ascii_case(&name))
            .unwrap_or(usize::MAX);
        let handlers = match device {
            Device::Trigger { .. }
            | Device::Kicker { .. }
            | Device::Target { .. }
            | Device::Trough { .. } => {
                vec![format!("{name}_Hit")]
            }
            Device::Bumper { .. } => vec![format!("{name}_Hit")],
            Device::Spinner { .. } => vec![format!("{name}_Spin")],
            Device::Slingshot { .. } => vec![format!("{name}_Slingshot")],
            Device::DropTarget { .. } | Device::Rollover { .. } => vec![format!("{name}_Hit")],
            Device::Rubber {
                slingshot: true, ..
            } => vec![format!("{name}_Slingshot")],
            Device::TargetBank { id, count, .. } => target_bank_names(id, *count)
                .into_iter()
                .map(|item| format!("{item}_Hit"))
                .collect(),
            Device::Subway { id, .. } => vec![format!("{}_Hit", subway_exit_name(id))],
            _ => Vec::new(),
        };
        devices_report.push(DeviceReport {
            id: device.id().to_owned(),
            native_name: name,
            kind: device.kind(),
            native_index: index,
            handlers,
        });
    }
    let collections: Vec<String> = table
        .collections
        .iter()
        .map(|collection| collection.name.clone())
        .collect();
    Ok(StripReport {
        devices: devices_report,
        collections,
        script_bytes: script.len(),
        script_sha256: crate::change_plan::sha(script.as_bytes()),
        donor_script_bytes,
        audit,
        lifecycle: Lifecycle {
            mode,
            init: names.init,
            key_down: names.key_down,
            key_up: names.key_up,
            hooked: hooked_handlers,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_ids_map_to_deterministic_native_names() {
        assert_eq!(native_name("flipper.left"), "FlipperLeft");
        assert_eq!(native_name("kicker-ball_release"), "KickerBallRelease");
        assert_eq!(native_name("target.score"), "TargetScore");
        assert_eq!(native_name(""), "Device");
        assert_eq!(native_name("1st"), "D1st");
    }

    #[test]
    fn audit_rejects_duplicates_unknown_objects_and_missing_handlers() {
        let objects = vec!["TargetScore".to_owned(), "KickerDrain".to_owned()];
        let required = vec![
            "Table1_Init".to_owned(),
            "KickerDrain_Hit".to_owned(),
            "TargetScore_Hit".to_owned(),
        ];
        let good = "Sub Table1_Init()\r\nEnd Sub\r\nSub KickerDrain_Hit()\r\nEnd Sub\r\n\
                    Sub TargetScore_Hit()\r\nEnd Sub\r\n";
        let clean = audit(&objects, &required, good, "");
        assert!(clean.clean(), "{clean:?}");
        assert_eq!(clean.handlers.len(), 3);

        let duplicated = format!("{good}Sub TargetScore_Hit()\r\nEnd Sub\r\n");
        let found = audit(&objects, &required, &duplicated, "");
        assert_eq!(found.duplicate_handlers, ["TargetScore_Hit"]);
        assert!(!found.clean());

        let stale = format!("{good}Sub TargetLab1_Hit()\r\nEnd Sub\r\n");
        let found = audit(&objects, &required, &stale, "");
        assert_eq!(found.unknown_object_handlers, ["TargetLab1_Hit"]);
        assert_eq!(found.stale_demo_references, ["TargetLab1"]);

        let missing = "Sub Table1_Init()\r\nEnd Sub\r\n";
        let found = audit(&objects, &required, missing, "");
        assert_eq!(
            found.missing_handlers,
            ["KickerDrain_Hit", "TargetScore_Hit"]
        );
    }

    #[test]
    fn a_donor_lifecycle_is_hooked_with_its_own_parameter_name() {
        let donor = "Option Explicit\r\nDim VpmActive\r\n\
                     Sub Table1_Init()\r\n    vpmInit Me\r\nEnd Sub\r\n\
                     Sub Table1_KeyDown(ByVal KeyCode)\r\n    vpmUpdateKeyDown KeyCode\r\nEnd Sub\r\n\
                     Sub Table1_KeyUp(ByRef KeyCode)\r\nEnd Sub\r\n";
        let names = LifecycleNames {
            init: "StripInit".into(),
            key_down: "StripKeyDown".into(),
            key_up: "StripKeyUp".into(),
        };
        let (hooked, list) = hook_donor(donor, &names).expect("hook");
        assert_eq!(list, ["Table1_Init", "Table1_KeyDown", "Table1_KeyUp"]);
        assert!(hooked.contains("Sub Table1_Init()\r\n    StripInit\r\n"));
        assert!(
            hooked.contains("Sub Table1_KeyDown(ByVal KeyCode)\r\n    StripKeyDown KeyCode\r\n")
        );
        assert!(hooked.contains("Sub Table1_KeyUp(ByRef KeyCode)\r\n    StripKeyUp KeyCode\r\n"));
        // The donor body is otherwise untouched.
        assert!(hooked.contains("    vpmInit Me\r\n"));
        assert!(hooked.contains("    vpmUpdateKeyDown KeyCode\r\n"));
        // Each handler is hooked once, even when the name appears twice.
        let doubled = format!("{donor}Sub Table1_Init()\r\nEnd Sub\r\n");
        let (_, list) = hook_donor(&doubled, &names).expect("hook");
        assert_eq!(list, ["Table1_Init", "Table1_KeyDown", "Table1_KeyUp"]);

        // A key handler without a parameter cannot be forwarded.
        let broken = "Sub Table1_KeyDown()\r\nEnd Sub\r\n";
        assert!(hook_donor(broken, &names).is_err());
        assert_eq!(
            first_parameter("Sub Table1_KeyDown(ByVal KeyCode)"),
            Some("KeyCode".to_owned())
        );
        assert_eq!(first_parameter("Sub Table1_Init()"), None);
    }

    #[test]
    fn a_donor_script_may_handle_its_own_objects_but_not_duplicate_declarations() {
        // A donor that handles its own objects is legitimate; only the
        // generated part is checked for unknown-object handlers.
        let donor = "Option Explicit\r\nDim DonorScore\r\nSub FlipperDonor_Hit()\r\nEnd Sub\r\n";
        let generated = "Dim StripScore\r\nSub Table1_Init()\r\nEnd Sub\r\n";
        let found = audit(
            &["TargetScore".to_owned()],
            &["Table1_Init".to_owned()],
            generated,
            donor,
        );
        assert!(found.clean(), "{found:?}");
        assert!(found.handlers.contains(&"FlipperDonor_Hit".to_owned()));

        // The same declaration in both parts is a duplicate.
        let colliding = "Dim DonorScore\r\nDim StripScore\r\nSub Table1_Init()\r\nEnd Sub\r\n";
        let found = audit(
            &["TargetScore".to_owned()],
            &["Table1_Init".to_owned()],
            colliding,
            donor,
        );
        assert_eq!(found.duplicate_declarations, ["DonorScore"]);
        assert!(!found.clean());

        // Multiple names on one Dim line are all declared.
        let multi = "Dim First, Second\r\nDim second\r\n";
        assert_eq!(declaration_names(multi), ["First", "Second", "second"]);

        // Procedure-local and class-scoped Dims, comments, type suffixes and
        // access modifiers are handled, and a donor's own object names do not
        // look like stale demonstration names.
        let donor_with_locals = "Dim GlobalA\r\n\
             Sub LoopOne()\r\n    Dim i, x, y ' counters, loop 1, 2\r\nEnd Sub\r\n\
             Sub LoopTwo()\r\n    Dim i\r\nEnd Sub\r\n\
             Function Count()\r\n    Dim s As String, arr(3)\r\n    Count = 0\r\nEnd Function\r\n\
             Class Dampener\r\n    Private Sub Class_Initialize\r\n        Dim BallPos\r\n    End Sub\r\n\
             Public Sub AddPoint(aIdx, aX, aY)\r\n        Dim coef\r\n    End Sub\r\nEnd Class\r\n\
             Class Tracker\r\n    Private Sub Class_Initialize\r\n        Dim BallPos\r\n    End Sub\r\n\
             Public Sub AddPoint(aIdx, aX, aY)\r\n        Dim coef\r\n    End Sub\r\nEnd Class\r\n\
             Sub RampLeft_Hit()\r\nEnd Sub\r\n";
        assert_eq!(declaration_names(donor_with_locals), ["GlobalA"]);
        let clean_generated = "Dim StripScore\r\nSub StripInit()\r\nEnd Sub\r\n";
        let found = audit(&[], &[], clean_generated, donor_with_locals);
        assert!(found.clean(), "{found:?}");
        assert!(found.stale_demo_references.is_empty());
        assert_eq!(found.duplicate_handlers, Vec::<String>::new());
    }

    #[test]
    fn a_250_kib_synthetic_script_is_audited_within_a_bounded_time() {
        let mut script = String::with_capacity(260 * 1024);
        script.push_str("Sub Table1_Init()\r\nEnd Sub\r\n");
        let mut index = 0;
        while script.len() < 250 * 1024 {
            script.push_str(&format!(
                "' filler line {index} for the throughput measurement\r\n"
            ));
            index += 1;
        }
        assert!(script.len() >= 250 * 1024);
        let started = std::time::Instant::now();
        let found = audit(&[], &["Table1_Init".to_owned()], &script, "");
        let elapsed = started.elapsed();
        assert!(found.clean(), "{found:?}");
        println!(
            "script_audit_bytes={} elapsed_ms={}",
            script.len(),
            elapsed.as_millis()
        );
        assert!(
            elapsed.as_secs() < 5,
            "auditing a 250 KiB script took {elapsed:?}"
        );
    }
}
