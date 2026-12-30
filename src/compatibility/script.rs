//! Static observations adapted from rrzz/vpxcompat ebb5bde (script.go,
//! issues.go, delta.go and vpw.go). Never evaluate script expressions.
use crate::script_analysis::{Token, declaration, scan_statements};
use std::collections::BTreeMap;

#[derive(Default, Debug, PartialEq)]
pub(super) struct ScriptFacts {
    pub valid: bool,

    pub calls: BTreeMap<String, Calls>,
    pub uses_pulse: bool,
    pub uses_vpm: bool,
    pub dynamic_sound: bool,
    pub features: BTreeMap<&'static str, usize>,
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct Calls {
    pub first: usize,
    pub second: Option<usize>,
    pub rapid: Option<usize>,
}

// Fold words once per source. Quoted strings stay distinct from identifiers,
// even in malformed argument lists.
fn token<'a>(t: &'a Token<'_>) -> &'a str {
    match t {
        Token::Word(v) | Token::Number(v) => v,
        Token::Quoted(_) => "\"",
        Token::Symbol(b) => match b {
            b'(' => "(",
            b')' => ")",
            b',' => ",",
            b'.' => ".",
            b'=' => "=",
            b'&' => "&",
            b'<' => "<",
            b'>' => ">",
            b'-' => "-",
            _ => "?",
        },
        Token::Other | Token::Unterminated => "?",
    }
}

// Split top-level arguments, including empty optionals. Quotes are opaque.
fn args<'a>(mut t: &'a [&'a str]) -> Option<Vec<&'a [&'a str]>> {
    if t.first() == Some(&"(") {
        t = t[1..].strip_suffix(&[")"])?;
    }
    let mut v = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (i, x) in t.iter().enumerate() {
        match *x {
            "(" => depth += 1,
            ")" => depth = depth.checked_sub(1)?,
            "," if depth == 0 => {
                v.push(&t[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    v.push(&t[start..]);
    (depth == 0).then_some(v)
}

fn bits(t: &[&str]) -> Option<u32> {
    match t.strip_suffix(&["&"]).unwrap_or(t) {
        [n] => {
            let n = n.strip_suffix('&').unwrap_or(n);
            match n.strip_prefix("&h") {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => match n.strip_prefix("&o") {
                    Some(octal) => u32::from_str_radix(octal, 8).ok(),
                    None => n.parse().ok(),
                },
            }
        }
        ["&", hex] => u32::from_str_radix(hex.strip_prefix('h')?, 16).ok(),
        _ => None,
    }
}
fn control_mask(control: &str, tail: &[&str]) -> Option<u32> {
    let a = args(tail)?;
    let checks = match (control, a.as_slice()) {
        ("addframe", [_, _, _, _, mask, array]) => match bits(mask)? {
            0 => array,
            value => return Some(value),
        },
        ("addchk", [_, _, _, array]) => array,
        _ => return None,
    };
    let values = args(checks.strip_prefix(&["array"])?)?;
    let (pairs, remainder) = values.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    pairs
        .iter()
        .try_fold(0, |mask, pair| Some(mask | bits(pair[1])?))
}

impl ScriptFacts {
    fn sound(&mut self, name: Option<&str>, tail: &[&str], line: usize, rapid: bool) {
        let (Some(name), Some(a)) = (name, args(tail)) else {
            self.dynamic_sound = true;
            return;
        };
        if a.first().copied() != Some(&["\""][..])
            || name.is_empty()
            || name.len() > 512
            || a.len() > 9
        {
            self.dynamic_sound = true;
            return;
        }
        match a.get(1).copied().unwrap_or_default() {
            [] => (),
            [n] if n.parse::<i32>().is_ok() => (),
            ["-", n] if n.parse::<u32>().is_ok() => return,
            _ => {
                self.dynamic_sound = true;
                return;
            }
        }
        match a.get(6).copied().unwrap_or_default() {
            [] | ["false" | "0"] => (),
            ["true" | "1"] => return,
            _ => {
                self.dynamic_sound = true;
                return;
            }
        }
        if self.calls.len() >= 16384 && !self.calls.contains_key(name) {
            self.dynamic_sound = true;
            return;
        }
        let entry = self.calls.entry(name.to_owned()).or_default();
        if entry.first == 0 {
            entry.first = line
        } else {
            entry.second.get_or_insert(line);
        }
        if rapid {
            entry.rapid.get_or_insert(line);
        }
    }
}

#[derive(Default)]
struct Side {
    bound: usize,
    wired: usize,
    handlers: usize,
    catch: Option<usize>,
    custom: bool,
}

#[derive(Default)]
struct Collision {
    sides: [Side; 2],
    inside: Option<usize>,
    classes: usize,
    methods: usize,
}

impl Collision {
    fn visit(&mut self, line: usize, t: &[&str], label: Option<&str>, same_line: bool) {
        match t {
            ["class", "flipperpolarity"] => self.classes += 1,
            ["public", "sub", "reprocessballs", "(", "aball", ")"]
            | ["sub", "reprocessballs", "(", "aball", ")"] => self.methods += 1,
            _ => (),
        }
        if let Some(i) = self.inside {
            let side = &mut self.sides[i];
            side.custom |= same_line;
            match t {
                ["end", "sub"] => self.inside = None,
                [
                    "checklivecatch",
                    "activeball",
                    ",",
                    name,
                    ",",
                    count,
                    ",",
                    "parm",
                ] if (*name, *count)
                    == [("leftflipper", "lfcount"), ("rightflipper", "rfcount")][i] =>
                {
                    side.custom |= side.catch.replace(line).is_some();
                }
                _ => {
                    side.custom |= t.contains(&"reprocessballs")
                        || matches!(t.first(), Some(&("if" | "exit" | "select" | "sub")))
                }
            }
            return;
        }
        for (i, (abbr, name, trigger, handler)) in [
            ("lf", "leftflipper", "triggerlf", "leftflipper_collide"),
            ("rf", "rightflipper", "triggerrf", "rightflipper_collide"),
        ]
        .into_iter()
        .enumerate()
        {
            let side = &mut self.sides[i];
            if t == ["set", abbr, "=", "new", "flipperpolarity"] {
                side.bound += 1;
            }
            if t == [abbr, ".", "setobjects", "\"", ",", name, ",", trigger] && label == Some(abbr)
            {
                side.wired += 1;
            }
            if t == ["sub", handler, "(", "parm", ")"] {
                side.handlers += 1;
                self.inside = Some(i);
            }
        }
    }
}

fn feature(name: &str) -> Option<&'static str> {
    Some(match name {
        "flipperpolarity" => "flipper-polarity",
        "flippertricks" => "flipper-tricks",
        "cortracker" => "cor-tracker",
        "dampener" => "dampeners",
        "slingshotcorrection" => "sling-correction",
        "bsupdate" | "dynamicbsupdate" => "ball-shadow",
        "rollingupdate" => "rolling",
        "audiopan" => "pan",
        "audiofade" => "fade",
        "randomsoundflipperupleft" => "fleep",
        "dtanimate" => "drop-targets",
        "stanimate" => "standups",
        _ => return None,
    })
}

fn quoted<'a>(tokens: &'a [Token<'_>], i: usize) -> Option<&'a str> {
    match tokens.get(i)? {
        Token::Quoted(s) => Some(s),
        _ => None,
    }
}

fn member(name: &str, prefix: &[&str]) -> Option<&'static str> {
    Some(match name {
        "videocapupdate" | "videocapheight" | "videocapwidth" => "videocap",
        "tableheight" | "tableadaptivevsync" | "maxseparation" | "zpd" | "plungerfilter"
        | "plungernormalize" | "enableantialiasing" | "enablefxaa" => "no-op",
        "backglassmode" | "fieldofview" | "inclination" | "layback" | "rotation" | "scalex"
        | "scaley" | "scalez" | "xlatex" | "xlatey" | "xlatez"
            if matches!(prefix, [.., "table1" | "activetable", "."]) =>
        {
            "camera"
        }
        _ => return None,
    })
}

fn dependency(api: &str, literal: &str) -> Option<&'static str> {
    Some(match (api, literal) {
        ("createobject", "pinupplayer.pindisplay" | "pinupplayer.puplayer") => "pinup",
        (
            "createobject",
            "wscript.shell" | "adodb.stream" | "msxml2.xmlhttp" | "winhttp.winhttprequest.5.1",
        ) => "windows-com",
        (
            "gettextfile",
            "nudgeplugin_blur2noaccel.vbs"
            | "nudgeplugin_blurnoaccel.vbs"
            | "nudgeplugin_mjraccelandtilt.vbs"
            | "nudgeplugin_robblurnoaccel.vbs"
            | "nudgeplugin_robnoaccel.vbs",
        ) => "nudge-include",
        _ => return None,
    })
}

fn ball(t: &[&str]) -> Option<f64> {
    let ["const", _, "=", tail @ ..] = t else {
        return None;
    };
    let value: f64 = match tail {
        [n] => n.parse().ok()?,
        [n, ".", m] => format!("{n}.{m}").parse().ok()?,
        _ => return None,
    };
    value.is_finite().then_some(value)
}

#[derive(Default, Debug, PartialEq)]
struct Observations {
    dynamic_code: bool,
    malformed: bool,
    exhausted: bool,
    conversions: Vec<&'static str>,
    facts: ScriptFacts,
    // All keys come from static allowlists. Keep the first line per subject.
    hits: BTreeMap<(&'static str, String), (usize, serde_json::Value)>,
    gaps: BTreeMap<&'static str, &'static str>,
}
impl Observations {
    fn hit(&mut self, id: &'static str, subject: &str, line: usize) {
        self.hits
            .entry((id, subject.to_owned()))
            .or_insert((line, serde_json::Value::Null));
    }
}

fn inspect(text: &str) -> anyhow::Result<Observations> {
    anyhow::ensure!(
        text.len() <= 8 * 1024 * 1024,
        "script exceeds analysis limit"
    );
    let mut o = Observations::default();
    let mut rapid = false;
    let mut collision = Collision::default();
    let mut vpm = None;
    let mut init = false;
    let mut forms = 0;
    let mut controls = None;
    let mut mask = Some(0u32);
    let mut source = text.replace("\r\n", "\n").replace('\r', "\n");
    source.make_ascii_lowercase();
    // Upstream conversion signatures can occur in comments and literals.
    // Report the marker as context without excluding converted tables.
    for (needle, marker) in [
        ("==== pad:", "conversion-pad"),
        ("==== unspike:", "conversion-unspike"),
        ("unspike.controller", "conversion-unspike-controller"),
        ("spike2vpx.controller", "conversion-spike2vpx"),
        ("padspike2.vbs", "conversion-padspike2"),
        ("vpmu.controller", "conversion-vpmu"),
        ("spike2.vbs", "conversion-spike2"),
    ] {
        if source.contains(needle) {
            o.conversions.push(marker);
        }
    }
    let mut constants = [false; 2];
    let mut previous_line = 0;
    let scan_result = scan_statements(&source, |line, tokens| {
        o.malformed |= tokens.contains(&Token::Unterminated);
        let t: Vec<_> = tokens.iter().map(token).collect();
        collision.visit(line, &t, quoted(tokens, 3), line == previous_line);
        previous_line = line;
        let decl = declaration(tokens);
        if let Some((name, _)) = decl {
            rapid = name.rsplit_once('_').is_some_and(|(_, suffix)| {
                matches!(suffix, "hit" | "spin" | "collide" | "timer" | "slingshot")
            });
        } else if matches!(t.as_slice(), ["end", "sub" | "function" | "property"]) {
            rapid = false;
        }
        if let ["const", name @ ("ballmass" | "ballsize"), ..] = t.as_slice() {
            let idx = usize::from(*name == "ballsize");
            let id = ["vpw-ballmass", "vpw-ballsize"][idx];
            if constants[idx] {
                o.gaps.insert(id, "duplicate-constant");
                o.hits.remove(&(id, "constant".into()));
            } else if let Some(value) = ball(&t) {
                let reference = if idx == 0 { 1.0 } else { 50.0 };
                if value != reference {
                    o.hits.insert(
                        (id, "constant".into()),
                        (line, serde_json::json!({"value":value})),
                    );
                }
            } else {
                o.gaps.insert(id, "computed-constant");
            }
            constants[idx] = true;
        }
        // Map parentheses once for direct TypeName and Games invocations.
        let mut stack = Vec::new();
        let mut pairs = vec![None; t.len()];
        for (i, x) in t.iter().enumerate() {
            if *x == "(" {
                stack.push(i)
            }
            if *x == ")" {
                if let Some(start) = stack.pop() {
                    pairs[start] = Some(i);
                } else {
                    o.malformed = true;
                }
            }
        }
        o.malformed |= !stack.is_empty();
        let mut saw_sound = false;
        let mut saw_control = false;
        for (i, &name) in t.iter().enumerate() {
            let prefix = &t[..i];
            let tail = &t[i + 1..];
            if let Some(f) = feature(name) {
                o.facts.features.entry(f).or_insert(line);
            }
            if matches!(
                name,
                "flipperpolarity"
                    | "flippertricks"
                    | "cortracker"
                    | "dampener"
                    | "fullstrokeeos_torque"
                    | "livestrokeeos_torque"
            ) {
                o.hit("script-tuning", name, line);
            }
            if decl.is_some() || matches!(t[0], "dim" | "redim" | "const" | "public" | "private") {
                continue;
            }
            let dot = prefix.ends_with(&["."]);
            if dot && let Some(id) = member(name, prefix) {
                o.hit(id, name, line);
            }
            match name {
                "execute" | "executeglobal" | "eval" => {
                    o.dynamic_code = true;
                }
                "vpmtimer" => o.facts.uses_pulse = true,
                "loadvpm" | "loadvpmalt" => {
                    vpm.get_or_insert(line);
                    o.facts.uses_vpm = true;
                }
                "vpminit" => init = true,
                "loadvalue" | "savevalue" if !tail.is_empty() && !tail.starts_with(&["="]) => {
                    o.hit("saved-values", name, line)
                }
                "keyvpmvolume" | "keyshowdips" | "keyframe" | "keydoublesize" => {
                    o.hit("key-conflict", name, line)
                }
                "createobject" | "gettextfile" | "playsound" => {
                    let at = i + 1 + usize::from(tail.starts_with(&["("]));
                    let value = quoted(tokens, at);
                    if name == "playsound" {
                        if saw_sound {
                            o.facts.dynamic_sound = true
                        } else {
                            o.facts.sound(value, tail, line, rapid);
                        }
                        saw_sound = true;
                    } else if let Some(literal) = value.filter(|_| {
                        if tail.starts_with(&["("]) {
                            t.get(at + 1) == Some(&")")
                        } else {
                            t.get(at + 1).is_none()
                        }
                    }) {
                        if let Some(id) = dependency(name, literal) {
                            o.hit(id, literal, line);
                        }
                    } else if name == "createobject" {
                        o.gaps.insert("windows-com", "dynamic-class");
                        o.gaps.insert("pinup", "dynamic-class");
                    } else {
                        o.gaps.insert("nudge-include", "dynamic-include");
                    }
                }
                "cvpmdips" if prefix.ends_with(&["new"]) => forms += 1,
                "addframe" | "addchk" if dot => {
                    controls.get_or_insert(line);
                    mask = if saw_control {
                        None
                    } else {
                        mask.and_then(|m| Some(m | control_mask(name, tail)?))
                    };
                    saw_control = true;
                }
                "games" | "typename" if tail.starts_with(&["("]) => {
                    let Some(end) = pairs[i + 1] else { continue };
                    let after = &t[end + 1..];
                    if name == "games" {
                        if after.starts_with(&[".", "roms"]) {
                            o.hit("pinmame-roms", "games.roms", line);
                        }
                        continue;
                    }
                    let Some(rest) = after
                        .strip_prefix(&["="])
                        .or_else(|| after.strip_prefix(&["<", ">"]))
                    else {
                        continue;
                    };
                    let Some(kind) = quoted(tokens, t.len() - rest.len()) else {
                        o.gaps.insert("element-typename", "dynamic-type");
                        continue;
                    };
                    if matches!(
                        kind,
                        "primitive"
                            | "flasher"
                            | "light"
                            | "bumper"
                            | "trigger"
                            | "surface"
                            | "flipper"
                            | "kicker"
                            | "ramp"
                            | "timer"
                            | "textbox"
                            | "gate"
                            | "spinner"
                            | "rubber"
                            | "plunger"
                            | "hittarget"
                    ) && rest.get(1) != Some(&"&")
                    {
                        o.hit("element-typename", kind, line);
                    }
                }
                _ => (),
            }
        }
    });
    if !matches!(scan_result, Ok(true)) {
        // Preserve earlier positive observations but do not infer absence.
        o.exhausted = scan_result.is_err();
        o.malformed |= !o.exhausted;
        return Ok(o);
    }
    if forms > 0
        && let Some(line) = controls
    {
        match mask {
            Some(u32::MAX) if forms == 1 => (),
            Some(m) if forms == 1 => {
                o.hits.insert(
                    ("dip-overwrite", "cvpmdips".into()),
                    (
                        line,
                        serde_json::json!({"uncovered_mask":format!("0x{:08X}",!m)}),
                    ),
                );
            }
            _ => {
                o.hit("dip-review", "cvpmdips", line);
                o.gaps.insert("dip-overwrite", "unresolved-masks");
            }
        }
    }
    if let Some(line) = vpm
        && !init
    {
        o.hit("vpm-init", "loadvpm", line);
    }
    let has = |k: &str| o.facts.features.contains_key(k);
    let flippers = has("flipper-polarity") || has("flipper-tricks");
    let audio = has("pan") && has("fade");
    if !flippers {
        o.hit("vpw-flippers", "markers", 0);
    }
    if !audio {
        o.hit("vpw-audio", "markers", 0);
    }
    if collision.classes == 1 && collision.methods == 1 && collision.inside.is_none() {
        for (side, name) in collision.sides.iter().zip(["lf", "rf"]) {
            if let Some(line) = side.catch
                && side.bound == 1
                && side.wired == 1
                && side.handlers == 1
                && !side.custom
            {
                o.hit("vpw-collision", name, line);
            }
        }
    }
    Ok(o)
}

pub(super) const IDS: &[&str] = &[
    "script-tuning",
    "dip-overwrite",
    "dip-review",
    "element-typename",
    "pinmame-roms",
    "saved-values",
    "nudge-include",
    "pinup",
    "windows-com",
    "key-conflict",
    "camera",
    "videocap",
    "encoding",
    "line-endings",
    "no-op",
    "vpm-init",
    "vpw-flippers",
    "vpw-audio",
    "vpw-ballmass",
    "vpw-ballsize",
    "vpw-collision",
];

fn script_gap(out: &mut super::Output, reason: &str) {
    for &id in IDS {
        if !matches!(id, "encoding" | "line-endings") {
            out.incomplete(id, reason);
        }
    }
}

fn inspect_bytes(raw: &[u8], mut hit: impl FnMut(&str, serde_json::Value)) -> bool {
    use serde_json::json;
    if raw.contains(&0) {
        hit("encoding", json!({"nul":true,"text_supported":false}));
        return false;
    }
    if std::str::from_utf8(raw).is_err() {
        hit(
            "encoding",
            json!({"utf8":false,"policy":"player_profile_single_byte"}),
        );
    }
    let breaks = raw.iter().filter(|b| matches!(b, b'\r' | b'\n')).count();
    let pairs = raw.windows(2).filter(|w| *w == b"\r\n").count();
    if breaks > pairs * 2 {
        hit(
            "line-endings",
            json!({"crlf":pairs,"bare_cr_or_lf":breaks-pairs*2}),
        );
    }
    true
}

pub(super) fn analyze(text: &str, raw: &[u8], out: &mut super::Output) -> ScriptFacts {
    use serde_json::json;
    if !inspect_bytes(raw, |id, detail| out.hit(id, "script", detail)) {
        out.incomplete("line-endings", "binary-script");
        script_gap(out, "binary-script");
        return ScriptFacts::default();
    }
    if text.is_empty() && !raw.is_empty() && raw != [0xef, 0xbb, 0xbf] {
        script_gap(out, "decode-failed");
        return ScriptFacts::default();
    }
    let Ok(mut o) = inspect(text) else {
        script_gap(out, "script-budget");
        return ScriptFacts::default();
    };
    o.facts.valid = !o.malformed && !o.exhausted && !o.dynamic_code;
    if o.exhausted {
        script_gap(out, "script-budget");
    } else if o.malformed {
        script_gap(out, "malformed-statement");
    } else if o.dynamic_code {
        script_gap(out, "external-or-dynamic-code");
    }
    out.markers
        .extend(o.conversions.into_iter().map(str::to_owned));
    for (id, reason) in o.gaps {
        out.incomplete(id, reason);
    }
    for ((id, subject), (line, detail)) in o.hits {
        out.hit(
            id,
            &subject,
            json!({"subject":subject,"line":(line>0).then_some(line),"detail":detail}),
        );
    }
    out.markers
        .extend(o.facts.features.keys().map(|k| k.to_string()));
    o.facts
}
#[cfg(test)]
mod tests {
    use super::super::Output;
    use super::*;

    #[test]
    fn selected_script_coverage() {
        let mut out = Output::default();
        let raw = b"\0x";
        assert!(!analyze("", raw, &mut out).valid);
        assert!(out.hits.contains_key(&("encoding".into(), "script".into())));
        assert_eq!(out.gaps.len(), IDS.len() - 1);

        let mut out = Output::default();
        let source = "ExecuteGlobal GetTextFile(file)\r\nTable1.Rotation=2";
        assert!(!analyze(source, source.as_bytes(), &mut out).valid);
        assert_eq!(out.gaps.len(), IDS.len() - 2);
        assert_eq!(out.hits[&("camera".into(), "rotation".into())]["line"], 2);

        let mut out = Output::default();
        let source = "Dim vpmTimer\r\nLoadVPM game\r\nvpmTimer.PulseSw 1";
        let facts = analyze(source, source.as_bytes(), &mut out);
        assert!(facts.valid && facts.uses_vpm && facts.uses_pulse);
        assert!(out.gaps.is_empty());
    }

    #[test]
    fn byte_observations() {
        for (raw, allowed, expected) in [
            (b"\0x\n".as_slice(), false, vec!["encoding"]),
            (b"x\xe9\r\n", true, vec!["encoding"]),
            (b"x\r\ny\rz\n", true, vec!["line-endings"]),
            (b"\r\n", true, vec![]),
            (b"", true, vec![]),
        ] {
            let mut actual = vec![];
            assert_eq!(
                inspect_bytes(raw, |id, _| actual.push(id.to_owned())),
                allowed
            );
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn malformed_and_converted() {
        let o=inspect("' ==== PAD: ==== UnSpike: UnSpike.Controller SPIKE2VPX.Controller PADSPIKE2.VBS VPMU.Controller SPIKE2.VBS\rx=\"open").unwrap();
        assert_eq!(o.conversions.len(), 7);
        assert!(o.malformed);
        assert!(inspect("x=TypeName(y").unwrap().malformed);
        assert!(inspect("x=1)").unwrap().malformed);
        assert!(inspect("PlaySound \"bell\" _").unwrap().malformed);
        assert!(
            inspect("ExecuteGlobal GetTextFile(f)")
                .unwrap()
                .dynamic_code
        );
        let o = inspect("Dim vpmTimer, LoadVPM, KeyShowDips").unwrap();
        assert!(!o.facts.uses_pulse && !o.facts.uses_vpm);
        assert!(!o.hits.keys().any(|(id, _)| *id == "key-conflict"));
    }

    #[test]
    #[ignore = "generated large script workload"]
    fn benchmark_script() {
        use std::fmt::Write;
        let mut script = String::from("Sub A_Hit()\r\n");
        for i in 0..100_000 {
            writeln!(
                script,
                "PlaySound \"bell{}\",0,1,Pan(x,y),0,0,false : Table1.Rotation=1\r",
                i % 10_000
            )
            .unwrap();
        }
        script.push_str("End Sub\r\n");
        let start = std::time::Instant::now();
        for _ in 0..3 {
            let o = inspect(&script).unwrap();
            assert_eq!(o.facts.calls.len(), 10_000);
            assert_eq!(o.hits[&("camera", "rotation".into())].0, 2);
            assert!(!o.facts.dynamic_sound);
        }
        eprintln!("{} bytes x 3 scans in {:?}", script.len(), start.elapsed());
    }
    fn hit(s: &str, id: &str) -> bool {
        let o = inspect(s).unwrap();
        assert_eq!(o, inspect(s).unwrap());
        o.hits.keys().any(|(k, _)| *k == id)
    }
    #[test]
    fn literal_and_member_cases() {
        for (id, yes, no) in [
            ("camera", "ActiveTable.rotation=1", "other.rotation=1"),
            ("videocap", "F.VideoCapWidth=1", "VideoCapWidth=1"),
            ("key-conflict", "If KeyFrame Then", "If KeyFrameX Then"),
            ("saved-values", "x=LoadValue(a,b)", "Dim LoadValue"),
            (
                "element-typename",
                "If TypeName(x)=\"Primitive\" Then",
                "If TypeName(x)=\"Object\" Then",
            ),
            (
                "pinmame-roms",
                "Controller.Games(x(1)).Roms",
                "Controller.Game(x).Roms",
            ),
            (
                "pinup",
                "CreateObject(\"PinUpPlayer.PinDisplay\")",
                "CreateObject(\"PinUpPlayer.\" & x)",
            ),
            (
                "windows-com",
                "CreateObject(\"WScript.Shell\")",
                "CreateObject(\"WScript.Shell\" & suffix)",
            ),
            (
                "nudge-include",
                "GetTextFile \"nudgeplugin_blurnoaccel.vbs\"",
                "GetTextFile \"x.vbs\"",
            ),
            ("no-op", "Table1.TableHeight=1", "TableHeight=1"),
            ("vpm-init", "LoadVPMAlt x", "LoadVPM x:vpmInit Me"),
            ("vpw-ballmass", "Const BallMass=2", "Const BallMass=1.0"),
            ("vpw-ballsize", "Const BallSize=45", "Const BallSize=50"),
            ("script-tuning", "FlipperTricks x", "FlipperTricksX x"),
        ] {
            assert!(hit(yes, id), "{id}");
            for neg in [
                no.to_string(),
                format!("Rem {yes}"),
                format!("' {yes}"),
                format!("x=\"{}\"", yes.replace('"', "\"\"")),
            ] {
                assert!(!hit(&neg, id), "{id} {neg}");
            }
        }
        for name in ["keyshowdips", "keyvpmvolume", "keydoublesize"] {
            assert!(hit(name, "key-conflict"));
        }
        for name in [
            "backglassmode",
            "fieldofview",
            "inclination",
            "layback",
            "rotation",
            "scalex",
            "scaley",
            "scalez",
            "xlatex",
            "xlatey",
            "xlatez",
        ] {
            assert!(hit(&format!("Table1.{name}"), "camera"));
        }
        for name in [
            "tableheight",
            "tableadaptivevsync",
            "maxseparation",
            "zpd",
            "plungerfilter",
            "plungernormalize",
            "enableantialiasing",
            "enablefxaa",
        ] {
            assert!(hit(&format!("x.{name}"), "no-op"));
        }
        for name in ["videocapupdate", "videocapheight", "videocapwidth"] {
            assert!(hit(&format!("x.{name}"), "videocap"));
        }
        for name in [
            "blur2noaccel",
            "blurnoaccel",
            "mjraccelandtilt",
            "robblurnoaccel",
            "robnoaccel",
        ] {
            assert!(hit(
                &format!("GetTextFile(\"NudgePlugin_{name}.vbs\")"),
                "nudge-include"
            ));
        }
        for name in [
            "wscript.shell",
            "adodb.stream",
            "msxml2.xmlhttp",
            "winhttp.winhttprequest.5.1",
        ] {
            assert!(hit(&format!("CreateObject(\"{name}\")"), "windows-com"));
        }
        assert!(
            inspect("GetTextFile name")
                .unwrap()
                .gaps
                .contains_key("nudge-include")
        );
        assert!(!hit("Const BallMass=2*x", "vpw-ballmass"));
        let limited = inspect(&format!("Table1.rotation=3\n{}", "+".repeat(4097))).unwrap();
        assert!(limited.exhausted);
        assert!(limited.hits.contains_key(&("camera", "rotation".into())));
        assert!(!hit("Const BallSize=42\nConst BallSize=50", "vpw-ballsize"));
    }
    #[test]
    fn dip_masks() {
        let prefix = "Set d=New cvpmDips\r.AddFrame 1,2,3,\"credit, price\",&H00FFFFFF&,Array(\"off\",0)\n.AddChk 1,2,3,Array(\"test\",";
        let o = inspect(&format!("{prefix}&H0F000000)")).unwrap();
        assert_eq!(
            o.hits[&("dip-overwrite", "cvpmdips".into())].1["uncovered_mask"],
            "0xF0000000"
        );
        for id in ["dip-overwrite", "dip-review"] {
            assert!(!hit(&format!("{prefix}&HFF000000)"), id));
        }
        for tail in ["customMask)", "-", "1+2)", "4294967296)"] {
            assert!(hit(&format!("{prefix}{tail}"), "dip-review"));
            assert!(!hit(&format!("{prefix}{tail}"), "dip-overwrite"));
        }
    }
    #[test]
    fn sound_scope() {
        let script = r#"Sub Sw_Spin()
PlaySound "Bark"
Call PlaySound("voice",0,1,Pan(x,y),0,0,false,true)
PlaySound "loop", -1
PlaySound "reuse",0,1,0,0,0,true
PlaySound "dynamic",0,1,0,0,0,reuse
PlaySound "part" & n
' PlaySound "comment"
Rem PlaySound "comment"
End Sub
PlaySound "music"
PlaySound "Music""#;
        let f = inspect(script).unwrap().facts;
        assert!(f.dynamic_sound);
        assert_eq!(f.calls.len(), 3);
        assert_eq!(f.calls["bark"].rapid, Some(2));
        assert_eq!(f.calls["voice"].rapid, Some(3));
        assert_eq!(f.calls["music"].second, Some(12));
        assert_eq!(f.calls["music"].rapid, None);
    }
    #[test]
    fn features() {
        let s = "FlipperPolarity flippertricks cortracker dampener slingshotcorrection bsupdate dynamicbsupdate rollingupdate audiopan audiofade randomsoundflipperupleft dtanimate stanimate";
        let o = inspect(s).unwrap();
        assert_eq!(o.facts.features.len(), 12);
        assert!(o.hits.keys().all(|(k, _)| *k == "script-tuning"));
        for muted in [format!("' {s}"), format!("x=\"{s}\"")] {
            assert!(inspect(&muted).unwrap().facts.features.is_empty());
            assert!(hit(&muted, "vpw-audio"));
            assert!(hit(&muted, "vpw-flippers"));
        }
        assert!(hit("AudioPan", "vpw-audio"));
        assert!(!hit("FlipperPolarity", "vpw-flippers"));
    }
    #[test]
    fn collision_guard() {
        let s = "Class FlipperPolarity\nPublic Sub ReProcessBalls(aBall)\nEnd Sub\nEnd Class\nDim LF : Set LF = New FlipperPolarity\nLF.SetObjects \"LF\", LeftFlipper, TriggerLF\nSub LeftFlipper_Collide(parm)\n CheckLiveCatch ActiveBall, LeftFlipper, LFCount, parm\nEnd Sub\n";
        assert!(hit(s, "vpw-collision"));
        assert!(!hit(&s.replace("\"LF\"", "\"RF\""), "vpw-collision"));
        for other in [
            s.replace("TriggerLF", "Other"),
            s.replace(
                "CheckLiveCatch",
                "LF.ReProcessBalls ActiveBall\nCheckLiveCatch",
            ),
            s.replace("CheckLiveCatch", "If x Then CheckLiveCatch"),
            format!("{s}Set LF=New FlipperPolarity"),
        ] {
            assert!(!hit(&other, "vpw-collision"));
        }
    }
}
