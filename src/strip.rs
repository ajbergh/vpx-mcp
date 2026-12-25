//! Phase 04: original, ROM-free playable strip recipes.
//!
//! A design lists typed devices with stable IDs. Each device emits one native
//! game item whose name is derived deterministically from the ID, named
//! collections, and one generated standalone script that separates the ball
//! lifecycle, the scoring handler and the input handlers. A donor script may
//! host nFozzy physics and Fleep mechanical events; the audit rejects
//! duplicate handlers and references to objects that were never generated.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use vpin::vpx::{
    VPX,
    collection::Collection,
    gameitem::{
        GameItemEnum,
        dragpoint::DragPoint,
        flipper::Flipper,
        gate::Gate,
        hittarget::{HitTarget, TargetType},
        kicker::{Kicker, KickerType},
        plunger::{Plunger, PlungerType},
        rubber::Rubber,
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
    Rubber {
        id: String,
        points: Vec<[f32; 2]>,
        height: f32,
        /// Lower edge of the obstacle in VPU. Defaults to the playfield.
        #[serde(default)]
        bottom: Option<f32>,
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
}

/// Retired demonstration names that must never reappear in a generated strip.
const STALE_DEMO_NAMES: [&str; 6] = [
    "TargetLab1",
    "TargetLab2",
    "TargetLab3",
    "BumperTopLeft",
    "InsertBumperBonus",
    "RampLeft",
];

fn handler_names(script: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in script.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        for keyword in ["sub ", "function "] {
            if !lower.starts_with(keyword) {
                continue;
            }
            let rest = &trimmed[keyword.len()..];
            let name: String = rest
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

/// Names declared with `Dim` or `Const` at the global scope of one script.
fn declaration_names(script: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in script.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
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
/// `generated` is the part this compiler emitted; `full` is the whole stored
/// script, which may start with a donor script. Duplicate handlers, duplicate
/// declarations and missing handlers are checked across the whole script, while
/// unknown-object handlers are only suspicious inside the generated part: a
/// donor script legitimately handles its own objects.
pub fn audit(object_names: &[String], required: &[String], generated: &str, full: &str) -> Audit {
    let handlers = handler_names(full);
    let mut seen = BTreeSet::new();
    let mut duplicate = BTreeSet::new();
    for handler in &handlers {
        if !seen.insert(handler.to_ascii_lowercase()) {
            duplicate.insert(handler.clone());
        }
    }
    let mut declared = BTreeSet::new();
    let mut duplicate_declarations = BTreeSet::new();
    for name in declaration_names(full) {
        if !declared.insert(name.to_ascii_lowercase()) {
            duplicate_declarations.insert(name);
        }
    }
    let objects: BTreeSet<String> = object_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut unknown = BTreeSet::new();
    for handler in handler_names(generated) {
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
            unknown.insert(handler);
        }
    }
    let present: BTreeSet<String> = handler_names(generated)
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|name| !present.contains(&name.to_ascii_lowercase()))
        .cloned()
        .collect();
    let stale: Vec<String> = STALE_DEMO_NAMES
        .iter()
        .filter(|name| {
            full.to_ascii_lowercase()
                .contains(&name.to_ascii_lowercase())
        })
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
            speed_pull: 0.5,
            speed_fire: 0.5,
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
        Device::Rubber { points, height, .. } => GameItemEnum::Rubber(Rubber {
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
        }),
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

struct Roles {
    left: String,
    right: String,
    plunger: String,
    release: String,
    drain: String,
    target: String,
    target_points: u32,
    trigger: String,
}

fn resolve_roles(devices: &[Device]) -> Result<Roles> {
    // (native name, device id) for each single-role slot.
    type Claim = Option<(String, String)>;
    let (mut left, mut right, mut plunger, mut release, mut drain, mut trigger): (
        Claim,
        Claim,
        Claim,
        Claim,
        Claim,
        Claim,
    ) = (None, None, None, None, None, None);
    let (mut target, mut points): (Claim, Option<u32>) = (None, None);
    let mut claim = |slot: &mut Claim, role: &str, device: &Device| -> Result<()> {
        if let Some((_, first)) = slot {
            bail!(
                "the strip accepts one {role}; '{first}' and '{}' both claim it",
                device.id()
            );
        }
        *slot = Some((native_name(device.id()), device.id().to_owned()));
        Ok(())
    };
    for device in devices {
        match device {
            Device::Flipper { side, .. } => match side {
                Side::Left => claim(&mut left, "left flipper", device)?,
                Side::Right => claim(&mut right, "right flipper", device)?,
            },
            Device::Plunger { .. } => claim(&mut plunger, "plunger", device)?,
            Device::Kicker { role, .. } => match role {
                KickerRole::Release => claim(&mut release, "ball release kicker", device)?,
                KickerRole::Drain => claim(&mut drain, "drain kicker", device)?,
            },
            Device::Trigger { .. } => claim(&mut trigger, "lane trigger", device)?,
            Device::Target { points: value, .. } => {
                claim(&mut target, "scoring target", device)?;
                points = Some(*value);
            }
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
    if drain.is_none() {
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
    let name = |slot: Claim| slot.map(|(name, _)| name).unwrap_or_default();
    Ok(Roles {
        left: name(left),
        right: name(right),
        plunger: name(plunger),
        release: name(release),
        drain: name(drain),
        target: name(target),
        target_points: points.unwrap_or(0),
        trigger: name(trigger),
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

fn required_handlers(roles: &Roles) -> Vec<String> {
    vec![
        "Table1_Init".to_owned(),
        "Table1_KeyDown".to_owned(),
        "Table1_KeyUp".to_owned(),
        "ReleaseBall".to_owned(),
        format!("{}_Hit", roles.release),
        format!("{}_Hit", roles.drain),
        format!("{}_Hit", roles.target),
        format!("{}_Hit", roles.trigger),
    ]
}

fn generate_script(roles: &Roles, balls: u32, donor_present: bool) -> String {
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
    script.push_str(
        "\r\nSub Table1_Init()\r\n\
         \x20   StripScore = 0\r\n",
    );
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
        "    Set StripCurrentBall = {}.CreateBall()\r\n    {}.Kick 0, 25\r\nEnd Sub\r\n\r\n",
        roles.release, roles.release
    ));
    script.push_str(&format!(
        "Sub {}_Hit()\r\n\
         \x20   ' The release kicker holds the new ball; it never scores.\r\n\
         End Sub\r\n\r\n",
        roles.release
    ));
    script.push_str(&format!(
        "Sub {}_Hit()\r\n\
         \x20   If Not StripBallActive Then Exit Sub\r\n\
         \x20   StripBallActive = False\r\n\
         \x20   {}.DestroyBall\r\n\
         \x20   StripBallsRemaining = StripBallsRemaining - 1\r\n\
         \x20   ReleaseBall\r\n\
         End Sub\r\n\r\n",
        roles.drain, roles.drain
    ));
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
    script.push_str(&format!(
        "Sub Table1_KeyDown(ByVal KeyCode)\r\n\
         \x20   If KeyCode = LeftFlipperKey Then {}.RotateToEnd\r\n\
         \x20   If KeyCode = RightFlipperKey Then {}.RotateToEnd\r\n\
         \x20   If KeyCode = PlungerKey Then {}.PullBack\r\n\
         End Sub\r\n\r\n\
         Sub Table1_KeyUp(ByVal KeyCode)\r\n\
         \x20   If KeyCode = LeftFlipperKey Then {}.RotateToStart\r\n\
         \x20   If KeyCode = RightFlipperKey Then {}.RotateToStart\r\n\
         \x20   If KeyCode = PlungerKey Then {}.Fire\r\n\
         End Sub\r\n",
        roles.left, roles.right, roles.plunger, roles.left, roles.right, roles.plunger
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
    }
    let roles = resolve_roles(devices)?;
    let mut items = Vec::with_capacity(devices.len());
    for device in devices {
        items.push(build_item(device)?);
    }
    let donor = donor_script.unwrap_or_default();
    let generated = generate_script(&roles, balls, !donor.trim().is_empty());
    let script = if donor.trim().is_empty() {
        generated.clone()
    } else {
        format!("{}\r\n\r\n{}", donor.trim_end(), generated)
    };
    let object_names: Vec<String> = items.iter().map(|item| item.name().to_owned()).collect();
    let required = required_handlers(&roles);
    let audit = audit(&object_names, &required, &generated, &script);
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
    let mut mechanism_names = Vec::new();
    for (device, item) in devices.iter().zip(items.into_iter()) {
        let index = table.gameitems.len();
        let name = item.name().to_owned();
        let mut handlers = Vec::new();
        match device {
            Device::Flipper { side, .. } => {
                flipper_names.push(name.clone());
                let _ = side;
            }
            Device::Plunger { .. }
            | Device::Gate { .. }
            | Device::Rubber { .. }
            | Device::Wall { .. } => mechanism_names.push(name.clone()),
            Device::Trigger { .. } | Device::Kicker { .. } | Device::Target { .. } => {
                handlers.push(format!("{name}_Hit"));
                switch_names.push(name.clone());
            }
        }
        table.gameitems.push(item);
        devices_report.push(DeviceReport {
            id: device.id().to_owned(),
            native_name: name,
            kind: device.kind(),
            native_index: index,
            handlers,
        });
    }
    let mut collections = Vec::new();
    for (name, items, fire_events) in [
        ("Flippers", flipper_names, false),
        ("Switches", switch_names, true),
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
    let names: Vec<String> = table
        .gameitems
        .iter()
        .map(|item| item.name().to_owned())
        .collect();
    let required = required_handlers(&roles);
    let without_donor = generate_script(&roles, balls, false);
    let with_donor = generate_script(&roles, balls, true);
    let generated: &str = if script.ends_with(&with_donor) {
        &script[script.len() - with_donor.len()..]
    } else {
        &script
    };
    let audit = audit(&names, &required, generated, &script);
    let mut devices_report = Vec::new();
    for device in devices {
        let name = native_name(device.id());
        let index = table
            .gameitems
            .iter()
            .position(|item| item.name().eq_ignore_ascii_case(&name))
            .unwrap_or(usize::MAX);
        let handlers = match device {
            Device::Trigger { .. } | Device::Kicker { .. } | Device::Target { .. } => {
                vec![format!("{name}_Hit")]
            }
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
    let donor_script_bytes = if script == without_donor {
        0
    } else if script.ends_with(&with_donor) {
        script
            .len()
            .saturating_sub(with_donor.len())
            .saturating_sub(4)
    } else {
        0
    };
    Ok(StripReport {
        devices: devices_report,
        collections,
        script_bytes: script.len(),
        script_sha256: crate::change_plan::sha(script.as_bytes()),
        donor_script_bytes,
        audit,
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
        let clean = audit(&objects, &required, good, good);
        assert!(clean.clean(), "{clean:?}");
        assert_eq!(clean.handlers.len(), 3);

        let duplicated = format!("{good}Sub TargetScore_Hit()\r\nEnd Sub\r\n");
        let found = audit(&objects, &required, &duplicated, &duplicated);
        assert_eq!(found.duplicate_handlers, ["TargetScore_Hit"]);
        assert!(!found.clean());

        let stale = format!("{good}Sub TargetLab1_Hit()\r\nEnd Sub\r\n");
        let found = audit(&objects, &required, &stale, &stale);
        assert_eq!(found.unknown_object_handlers, ["TargetLab1_Hit"]);
        assert_eq!(found.stale_demo_references, ["TargetLab1"]);

        let missing = "Sub Table1_Init()\r\nEnd Sub\r\n";
        let found = audit(&objects, &required, missing, missing);
        assert_eq!(
            found.missing_handlers,
            ["KickerDrain_Hit", "TargetScore_Hit"]
        );
    }

    #[test]
    fn a_donor_script_may_handle_its_own_objects_but_not_duplicate_declarations() {
        // A donor that handles its own objects is legitimate; only the
        // generated part is checked for unknown-object handlers.
        let donor = "Option Explicit\r\nDim DonorScore\r\nSub FlipperDonor_Hit()\r\nEnd Sub\r\n";
        let generated = "Dim StripScore\r\nSub Table1_Init()\r\nEnd Sub\r\n";
        let full = format!("{donor}\r\n\r\n{generated}");
        let found = audit(
            &["TargetScore".to_owned()],
            &["Table1_Init".to_owned()],
            generated,
            &full,
        );
        assert!(found.clean(), "{found:?}");
        assert!(found.handlers.contains(&"FlipperDonor_Hit".to_owned()));

        // The same declaration in both parts is a duplicate.
        let colliding = format!("{donor}\r\n\r\nDim DonorScore\r\n{generated}");
        let found = audit(
            &["TargetScore".to_owned()],
            &["Table1_Init".to_owned()],
            generated,
            &colliding,
        );
        assert_eq!(found.duplicate_declarations, ["DonorScore"]);
        assert!(!found.clean());

        // Multiple names on one Dim line are all declared.
        let multi = "Dim First, Second\r\nDim second\r\n";
        assert_eq!(declaration_names(multi), ["First", "Second", "second"]);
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
        let found = audit(&[], &["Table1_Init".to_owned()], &script, &script);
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
