//! Read-only static checks adapted from rrzz/vpxcompat ebb5bde (table, issues,
//! delta and audio). Only the relevant item types and sound metadata are decoded.
use super::script::ScriptFacts;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
#[derive(Default, Clone)]
struct DragPoint {
    x: f32,
    y: f32,
    smooth: bool,
}

struct Sound {
    name: String,
    wav_channels: Option<u16>,
    playfield: bool,
}

fn word(reader: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn string(reader: &mut impl Read) -> Result<String> {
    let len = word(reader)? as usize;
    ensure!(len <= 4096, "oversized sound metadata");
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok(bytes.into_iter().map(char::from).collect())
}

// 1031+ has three prefixed strings, optional WAVEFORMATEX, payload
// byte count, samples, then a routing byte and four i32 parameters.
fn sound(reader: &mut (impl Read + Seek), len: u64) -> Result<Sound> {
    let name = string(reader)?.to_ascii_lowercase();
    ensure!(
        !name.is_empty() && name.len() <= 256 && !name.contains('\0'),
        "invalid sound name"
    );
    let path = string(reader)?.to_ascii_lowercase();
    string(reader)?;
    let file = path.rsplit(['/', '\\']).next().unwrap_or("");
    let wav_channels = match file.rsplit_once('.').map(|(_, ext)| ext) {
        Some("mp3" | "ogg" | "flac") => None,
        None | Some("wav") => {
            let mut fmt = [0; 18];
            reader.read_exact(&mut fmt)?;
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            ensure!(
                channels > 0 && fmt[..2] != [0; 2] && fmt[4..8] != [0; 4],
                "invalid WAV format, rate or channel count"
            );
            Some(channels)
        }
        _ => anyhow::bail!("unknown audio extension"),
    };
    let payload = u64::from(word(reader)?);
    ensure!(
        payload > 0 && reader.stream_position()? + payload + 17 == len,
        "invalid sound length"
    );
    reader.seek(SeekFrom::Start(len - 17))?;
    let mut trailer = [0; 17];
    reader.read_exact(&mut trailer)?;
    ensure!(trailer[0] <= 1, "unknown sound routing");
    Ok(Sound {
        name,
        wav_channels,
        playfield: trailer[0] == 0,
    })
}

fn orient(a: &DragPoint, b: &DragPoint, c: &DragPoint) -> f64 {
    let x = |p: &DragPoint| f64::from(p.x) - f64::from(a.x);
    let y = |p: &DragPoint| f64::from(p.y) - f64::from(a.y);
    x(b) * y(c) - y(b) * x(c)
}

// A proper interior crossing excludes shared endpoints, collinear overlaps
// and edges incident to a smooth point. Charge work across the whole table.
fn crossing(points: &[DragPoint], remaining: &mut usize) -> Result<Option<(usize, usize)>> {
    let n = points.len();
    ensure!(
        n <= 1024 && points.iter().all(|p| p.x.is_finite() && p.y.is_finite()),
        "invalid or oversized wall"
    );
    for (i, a) in points.iter().enumerate() {
        let b = &points[(i + 1) % n];
        if a.smooth || b.smooth {
            continue;
        }
        for j in i + 2..n {
            ensure!(*remaining > 0, "wall comparison budget exhausted");
            *remaining -= 1;
            let c = &points[j];
            let d = &points[(j + 1) % n];
            if c.smooth || d.smooth || (i == 0 && j == n - 1) {
                continue;
            }
            if orient(a, b, c) * orient(a, b, d) < 0.0 && orient(c, d, a) * orient(c, d, b) < 0.0 {
                return Ok(Some((i + 1, j + 1)));
            }
        }
    }
    Ok(None)
}

// Keep actual presence distinct from defaults a full editor decoder supplies.
// Record payloads borrow their input. CODE is special and never retained here.
#[derive(Default)]
struct Fields<'a> {
    data: std::collections::BTreeMap<&'a [u8], &'a [u8]>,
    points: Vec<DragPoint>,
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, tail) = bytes
        .split_at_checked(n)
        .ok_or_else(|| anyhow::anyhow!("truncated record"))?;
    *bytes = tail;
    Ok(head)
}

impl<'a> Fields<'a> {
    fn parse(mut bytes: &'a [u8], game: bool) -> Result<Self> {
        let mut fields = Self::default();
        if game {
            for record in crate::gamedata_records::records(bytes)? {
                let tag = &bytes[record.full.start + 4..record.payload.start];
                if matches!(
                    tag,
                    b"SEDT"
                        | b"SSND"
                        | b"PHPR"
                        | b"BLSM"
                        | b"GLAS"
                        | b"GLAB"
                        | b"GAVT"
                        | b"FRCT"
                        | b"ELAS"
                        | b"ELFA"
                        | b"PFSC"
                        | b"SCAT"
                ) {
                    ensure!(
                        fields.data.insert(tag, &bytes[record.payload]).is_none(),
                        "duplicate GameData field"
                    );
                }
            }
            return Ok(fields);
        }
        let mut point = None;
        let mut smooth = None;
        let mut inside = false;
        let mut nested_end = None;
        for _ in 0..65536 {
            let start = bytes;
            let length = word(&mut bytes)? as usize;
            let mut record = take(&mut bytes, length)?;
            let tag = take(&mut record, 4)?;
            match tag {
                b"DPNT" => {
                    ensure!(
                        !inside && fields.points.len() < 1024,
                        "invalid point or point budget exceeded"
                    );
                    // Some writers include the child in the DPNT length.
                    nested_end = (!record.is_empty()).then_some(bytes.len());
                    bytes = &start[8..];
                    inside = true;
                }
                b"VCEN" if inside => {
                    ensure!(point.is_none() && record.len() == 8, "invalid position");
                    point = Some(DragPoint {
                        x: f32::from_bits(word(&mut record)?),
                        y: f32::from_bits(word(&mut record)?),
                        ..Default::default()
                    });
                }
                b"SMTH" if inside => {
                    ensure!(
                        smooth.is_none() && record.len() == 4,
                        "invalid smoothing field"
                    );
                    smooth = Some(word(&mut record)? != 0);
                }
                b"ENDB" if inside => {
                    ensure!(
                        record.is_empty() && nested_end.is_none_or(|end| bytes.len() == end),
                        "invalid nested ENDB"
                    );
                    let mut p = point
                        .take()
                        .ok_or_else(|| anyhow::anyhow!("missing point position"))?;
                    p.smooth = smooth
                        .take()
                        .ok_or_else(|| anyhow::anyhow!("unknown smoothing"))?;
                    fields.points.push(p);
                    inside = false;
                }
                b"ENDB" => {
                    ensure!(record.is_empty() && bytes.is_empty(), "trailing BIFF data");
                    return Ok(fields);
                }
                b"BWTH" | b"VSBL" | b"TBVI" | b"NAME" | b"TMON" | b"TMIN" | b"GSUP" | b"GVSB"
                | b"LGTH" | b"HGTH" | b"LEMO" | b"FATH" | b"SURF" | b"KHAC" | b"EBLD"
                    if !inside =>
                {
                    ensure!(
                        fields.data.insert(tag, record).is_none(),
                        "duplicate BIFF field"
                    );
                }
                _ => {}
            }
        }
        anyhow::bail!("record budget exhausted")
    }

    fn get(&self, tag: &[u8]) -> Result<u32> {
        let mut value = *self
            .data
            .get(tag)
            .ok_or_else(|| anyhow::anyhow!("missing BIFF field"))?;
        ensure!(value.len() == 4, "invalid field length");
        word(&mut value)
    }

    fn number(&self, tag: &[u8]) -> Result<f32> {
        let f = f32::from_bits(self.get(tag)?);
        ensure!(f.is_finite(), "nonfinite field");
        Ok(f)
    }

    fn text(&self, tag: &[u8]) -> Result<String> {
        let mut value = *self
            .data
            .get(tag)
            .ok_or_else(|| anyhow::anyhow!("missing name"))?;
        let n = word(&mut value)? as usize;
        ensure!(n == value.len() && n <= 512, "invalid string length");
        let text = if tag == b"NAME" {
            ensure!(n.is_multiple_of(2), "invalid wide string");
            String::from_utf16(
                &value
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            )?
        } else {
            value.iter().copied().map(char::from).collect()
        };
        ensure!(!text.contains('\0') && text.len() <= 256, "invalid name");
        Ok(text.to_ascii_lowercase())
    }
}

const TUNING: [(&str, &[u8], f32, f32, f32); 6] = [
    ("vpw-gavt", b"GAVT", 0.97, 0.97, 1.81751),
    ("vpw-frct", b"FRCT", 0.15, 0.25, 1.),
    ("vpw-elas", b"ELAS", 0.25, 0.25, 1.),
    ("vpw-elfa", b"ELFA", 0., 0., 1.),
    ("vpw-pfsc", b"PFSC", 0., 0., 1.),
    ("vpw-scat", b"SCAT", 2., 2., 1.),
];

fn glass(fields: &Fields<'_>) -> Result<Option<Value>> {
    let top = fields.number(b"GLAS")?;
    let bottom = if fields.data.contains_key(b"GLAB".as_slice()) {
        fields.number(b"GLAB")?
    } else {
        top
    };
    Ok((bottom < 100. / 1.0625 || bottom > top)
        .then(|| json!({"top_vpu":top,"bottom_vpu":bottom,"bottom_inferred":!fields.data.contains_key(b"GLAB".as_slice())})))
}

fn gate(fields: &Fields<'_>) -> Result<Option<Value>> {
    if fields.get(b"GSUP")? == 0 || fields.get(b"GVSB")? == 0 {
        return Ok(None);
    }
    let l = fields.number(b"LGTH")?;
    let h = fields.number(b"HGTH")?;
    Ok((l > 0. && h - 0.05 * l < 50. && h + 0.088 * l > 0.)
        .then(|| json!({"height_vpu":h,"length_vpu":l,"assumed_ball_diameter_vpu":50,"visible_supports":true})))
}

fn kicker(fields: &Fields<'_>) -> Result<Option<Value>> {
    if fields.get(b"LEMO")? != 0
        || fields.get(b"FATH")? != 0
        || (fields.data.contains_key(b"EBLD".as_slice()) && fields.get(b"EBLD")? == 0)
        || (fields.data.contains_key(b"KHAC".as_slice()) && fields.number(b"KHAC")? >= 1.)
    {
        return Ok(None);
    }
    let surface = fields.text(b"SURF")?;
    Ok((!surface.trim().is_empty())
        .then(|| json!({"named_surface":true,"surface_elevation":"unverified","fall_through":false,"legacy_mode":false})))
}

fn short_timer(fields: &Fields<'_>) -> Result<Option<Value>> {
    if fields.get(b"TMON")? == 0 {
        return Ok(None);
    }
    let interval = fields.get(b"TMIN")? as i32;
    ensure!(interval >= 0, "special timer interval");
    Ok((1..17)
        .contains(&interval)
        .then(|| json!({"enabled":true,"interval_ms":interval})))
}

fn light(fields: &Fields<'_>) -> Result<Option<Value>> {
    let intensity = fields.number(b"BWTH")?;
    Ok((intensity < 0.).then(|| json!({"BWTH":intensity})))
}

const OBJECTS: &[&str] = &[
    "wall-crossing",
    "negative-light",
    "short-timer",
    "gate-clearance",
    "kicker-surface",
    "missing-pulse-timer",
    "missing-vpm-timer",
];
const AUDIO: &[&str] = &["wav-retrigger", "compressed-overlap", "playfield-audio"];

#[derive(Default)]
struct Observations {
    hits: Vec<(&'static str, String, Option<usize>, Value)>,
    gaps: std::collections::BTreeMap<&'static str, &'static str>,
}

impl Observations {
    fn gap(&mut self, ids: &[&'static str], reason: &'static str) {
        for id in ids {
            self.gaps.entry(id).or_insert(reason);
        }
    }

    fn hit(&mut self, id: &'static str, name: &str, line: Option<usize>, detail: Value) {
        if self.hits.len() >= 2048 {
            self.gap(&[id], "binary finding limit");
        } else {
            self.hits.push((id, name.to_owned(), line, detail));
        }
    }

    fn check(&mut self, id: &'static str, name: &str, outcome: Result<Option<Value>>) {
        match outcome {
            Ok(Some(detail)) => self.hit(id, name, None, detail),
            Ok(None) => {}
            Err(_) => self.gap(&[id], "missing or invalid stored field"),
        }
    }

    fn settings(&mut self, fields: &Fields<'_>) {
        self.check(
            "legacy-ball",
            "table",
            fields
                .get(b"BLSM")
                .map(|v| (v != 0).then(|| json!({"BLSM":v}))),
        );
        self.check("glass-height", "table", glass(fields));
        for (id, tag, low, high, scale) in TUNING {
            self.check(
                id,
                "table",
                fields.number(tag).map(|v| {
                    let value = v / scale;
                    (value < low - 0.0001 || value > high + 0.0001).then(|| {
                        json!({"stored":v,"editor_value":value,"optional_range":[low,high],"tolerance":0.0001})
                    })
                }),
            );
        }
    }

    fn audio(
        &mut self,
        file: &mut cfb::CompoundFile<std::fs::File>,
        fields: &Fields<'_>,
        facts: &ScriptFacts,
    ) -> Result<()> {
        let count = fields.get(b"SSND")?;
        ensure!(count <= 20_000, "sound count");
        let mut sounds = std::collections::BTreeMap::new();
        for i in 0..count {
            let result = (|| {
                let mut stream = file.open_stream(format!("/GameStg/Sound{i}"))?;
                let len = stream.len();
                sound(&mut stream, len)
            })();
            let Ok(s) = result else {
                self.gap(AUDIO, "unclassified or missing sound");
                continue;
            };
            let slot = sounds
                .entry(s.name.clone())
                .and_modify(|s| *s = None)
                .or_insert(Some(s));
            // Duplicate names cannot establish which sample the player selects.
            if slot.is_none() {
                self.gap(AUDIO, "ambiguous sound name");
            }
        }
        if facts.dynamic_sound || facts.calls.keys().any(|n| !sounds.contains_key(n)) {
            self.gap(&AUDIO[..2], "dynamic playback or unresolved sound");
        }
        for (name, s) in sounds {
            let Some(s) = s else { continue };
            if s.playfield && s.wav_channels.is_some_and(|c| c > 1) {
                self.hit(
                    "playfield-audio",
                    &name,
                    None,
                    json!({"wav_channels":s.wav_channels,"route":0}),
                );
            }
            let Some(call) = facts.calls.get(&name) else {
                continue;
            };
            if let Some(line) = call.rapid {
                let id = if s.wav_channels.is_some() {
                    "wav-retrigger"
                } else {
                    "compressed-overlap"
                };
                self.hit(
                    id,
                    &name,
                    Some(line),
                    json!({"trigger":"event_callback","finite":true,"use_existing":false,"wav_channels":s.wav_channels}),
                );
            } else if s.wav_channels.is_none()
                && let Some(second) = call.second
            {
                self.hit(
                    "compressed-overlap",
                    &name,
                    Some(call.first),
                    json!({"trigger":"multiple_calls","second_line":second,"finite":true,"use_existing":false}),
                );
            }
        }
        Ok(())
    }
}

fn item_bytes(
    file: &mut cfb::CompoundFile<std::fs::File>,
    i: u32,
    budget: &mut u64,
) -> Result<Option<(u32, Vec<u8>)>> {
    let mut stream = file.open_stream(format!("/GameStg/GameItem{i}"))?;
    let kind = word(&mut stream)?;
    if !matches!(kind, 0 | 2 | 7 | 8 | 10) {
        return Ok(None);
    }
    let len = stream.len();
    ensure!(len <= 2 << 20 && len <= *budget, "item budget");
    *budget -= len;
    let mut bytes = vec![0; len as usize - 4];
    stream.read_exact(&mut bytes)?;
    Ok(Some((kind, bytes)))
}

fn wall(fields: &Fields<'_>, pairs: &mut usize, obs: &mut Observations) -> Result<Option<Value>> {
    ensure!(
        !(fields.data.contains_key(b"VSBL".as_slice())
            && fields.data.contains_key(b"TBVI".as_slice())),
        "ambiguous visibility"
    );
    let visible = if fields.data.contains_key(b"VSBL".as_slice()) {
        fields.get(b"VSBL")?
    } else {
        fields.get(b"TBVI")?
    };
    if visible == 0 {
        return Ok(None);
    }
    let n = fields.points.len();
    ensure!(n >= 3, "incomplete wall");
    if fields.points.iter().any(|p| p.smooth) {
        obs.gap(&["wall-crossing"], "smooth wall segments unassessed");
    }
    Ok(crossing(&fields.points, pairs)?
        .map(|(i, j)| json!({"edges_one_based":[[i,i%n+1],[j,j%n+1]],"point_count":n})))
}

impl Observations {
    fn items(
        &mut self,
        file: &mut cfb::CompoundFile<std::fs::File>,
        fields: &Fields<'_>,
        facts: &ScriptFacts,
    ) -> Result<()> {
        let count = fields.get(b"SEDT")?;
        ensure!(count <= 50_000, "item count");
        let mut names = BTreeSet::new();
        let mut timers = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        let mut pairs = 8_000_000;
        let mut bytes_left = 64 << 20;
        let modern = match fields.get(b"PHPR") {
            Ok(0) => false,
            Ok(1) => true,
            Err(_) if !fields.data.contains_key(b"PHPR".as_slice()) => false,
            _ => {
                self.gap(
                    &["script-tuning", "gate-clearance", "kicker-surface"],
                    "unknown physics profile",
                );
                true
            }
        };
        for i in 0..count {
            let (kind, bytes) = match item_bytes(file, i, &mut bytes_left) {
                Ok(Some(data)) => data,
                Ok(None) => continue,
                Err(_) => {
                    self.gap(OBJECTS, "missing or oversized game item");
                    continue;
                }
            };
            let Ok(item) = Fields::parse(&bytes, false) else {
                self.gap(OBJECTS, "malformed game item");
                continue;
            };
            let Some(name) = item.text(b"NAME").ok().filter(|s| !s.trim().is_empty()) else {
                self.gap(OBJECTS, "missing or invalid object name");
                continue;
            };
            if !names.insert(name.clone()) {
                self.gap(OBJECTS, "ambiguous object name");
                ambiguous.insert(name);
                continue;
            }
            if matches!(kind, 2 | 8 | 10) {
                self.check("short-timer", &name, short_timer(&item));
            }
            match kind {
                0 => {
                    let result = wall(&item, &mut pairs, self);
                    self.check("wall-crossing", &name, result);
                }
                2 => {
                    timers.insert(name);
                }
                7 => self.check("negative-light", &name, light(&item)),
                8 if !modern => self.check("kicker-surface", &name, kicker(&item)),
                10 if !modern => self.check("gate-clearance", &name, gate(&item)),
                _ => {}
            }
        }
        self.hits
            .retain(|(id, subject, _, _)| !OBJECTS.contains(id) || !ambiguous.contains(subject));
        // Never infer absence from a partial inventory.
        for (id, used, timer) in [
            ("missing-pulse-timer", facts.uses_pulse, "pulsetimer"),
            ("missing-vpm-timer", facts.uses_vpm, "pinmametimer"),
        ] {
            if used && !timers.contains(timer) && !self.gaps.contains_key(id) {
                self.hit(
                    id,
                    timer,
                    None,
                    json!({"expected_timer":timer,"stored":false,"runtime_creation":"unknown"}),
                );
            }
        }
        Ok(())
    }
}

pub(super) const IDS: &[&str] = &[
    "wall-crossing",
    "negative-light",
    "short-timer",
    "gate-clearance",
    "kicker-surface",
    "missing-pulse-timer",
    "missing-vpm-timer",
    "wav-retrigger",
    "compressed-overlap",
    "playfield-audio",
    "glass-height",
    "legacy-ball",
    "vpw-gavt",
    "vpw-frct",
    "vpw-elas",
    "vpw-elfa",
    "vpw-pfsc",
    "vpw-scat",
];

// A smaller declared count must not hide extra streams. Opening every declared
// index below catches holes even when the total happens to agree.
fn inventory(
    file: &cfb::CompoundFile<std::fs::File>,
    fields: &Fields<'_>,
    obs: &mut Observations,
) -> Result<()> {
    let mut items = 0;
    let mut sounds = 0;
    for (i, entry) in file.read_storage("/GameStg")?.enumerate() {
        ensure!(i < 100_000, "directory budget exceeded");
        let name = entry.name().to_ascii_lowercase();
        if name.starts_with("gameitem") {
            items += 1;
        }
        if name.starts_with("sound") {
            sounds += 1;
        }
    }
    if fields.get(b"SEDT").ok() != Some(items) {
        obs.gap(OBJECTS, "inconsistent item count");
    }
    if fields.get(b"SSND").ok() != Some(sounds) {
        obs.gap(AUDIO, "inconsistent sound count");
    }
    Ok(())
}

pub(super) fn analyze(
    path: &std::path::Path,
    facts: Option<&ScriptFacts>,
    out: &mut super::Output,
) -> Result<()> {
    let mut file = cfb::open(path)?;
    let mut version = file.open_stream("/GameStg/Version")?;
    ensure!(
        version.len() == 4 && matches!(word(&mut version)?, 1072 | 1080),
        "unassessed VPX layout"
    );
    let mut stream = file.open_stream("/GameStg/GameData")?;
    ensure!(
        stream.len() <= 64 << 20,
        "GameData exceeds binary scan budget"
    );
    let mut bytes = vec![0; stream.len() as usize];
    stream.read_exact(&mut bytes)?;
    let fields = Fields::parse(&bytes, true)?;
    if fields.data.contains_key(b"PHPR".as_slice()) {
        match fields.get(b"PHPR") {
            Ok(0) => (),
            Ok(1) => out.suppress("script-tuning"),
            _ => {
                out.suppress("script-tuning");
                out.incomplete("script-tuning", "unknown-physics-profile");
            }
        }
    }
    let mut obs = Observations::default();
    obs.settings(&fields);
    if inventory(&file, &fields, &mut obs).is_err() {
        obs.gap(OBJECTS, "incomplete stream inventory");
        obs.gap(AUDIO, "incomplete stream inventory");
    }
    let fallback = ScriptFacts::default();
    let facts = facts.unwrap_or(&fallback);
    if !facts.valid {
        obs.gap(
            &[
                "wav-retrigger",
                "compressed-overlap",
                "missing-pulse-timer",
                "missing-vpm-timer",
            ],
            "effective script unavailable",
        );
    }
    if obs.items(&mut file, &fields, facts).is_err() {
        obs.gap(OBJECTS, "incomplete or malformed object inventory");
    }
    if obs.audio(&mut file, &fields, facts).is_err() {
        obs.gap(AUDIO, "incomplete sound inventory");
    }
    for (id, name, line, detail) in obs.hits {
        out.hit(id, &name, serde_json::json!({"line":line,"detail":detail}));
    }
    for (id, reason) in obs.gaps {
        out.incomplete(id, reason);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamedata_records::sized;
    use std::io::{Cursor, Write};

    fn rec(tag: &[u8; 4], value: u32) -> Vec<u8> {
        sized(tag, &value.to_le_bytes()).unwrap()
    }
    fn end() -> Vec<u8> {
        sized(b"ENDB", &[]).unwrap()
    }
    fn sized_string(data: &[u8]) -> Vec<u8> {
        let mut buf = (data.len() as u32).to_le_bytes().to_vec();
        buf.extend(data);
        buf
    }

    #[test]
    fn wall_delta() -> Result<()> {
        for (visible, smooth, cross, hit) in [
            (1, 0, true, true),
            (1, 1, true, false),
            (0, 0, true, false),
            (1, 0, false, false),
        ] {
            let mut data = rec(b"VSBL", visible);
            let mut points = [(0f32, 0f32), (5., 0.), (5., 5.), (0., 5.)];
            if cross {
                points.swap(1, 2);
            }
            for (x, y) in points {
                data.extend(sized(b"DPNT", &[])?);
                data.extend(sized(
                    b"VCEN",
                    &[x.to_le_bytes(), y.to_le_bytes()].concat(),
                )?);
                data.extend(rec(b"SMTH", smooth));
                data.extend(end());
            }
            data.extend(end());
            let fields = Fields::parse(&data, false)?;
            let mut obs = Observations::default();
            let result = wall(&fields, &mut 100, &mut obs)?;
            assert_eq!(result.is_some(), hit);
            assert_eq!(obs.gaps.contains_key("wall-crossing"), smooth != 0);
            if hit {
                assert_eq!(result.unwrap()["edges_one_based"], json!([[1, 2], [3, 4]]));
            }
            if smooth == 0 {
                assert!(crossing(&fields.points, &mut 0).is_err());
            }
            data.pop();
            assert!(Fields::parse(&data, false).is_err());
        }
        let p = DragPoint::default();
        assert!(crossing(&vec![p.clone(); 1025], &mut 100).is_err());
        assert_eq!(crossing(&vec![p; 4], &mut 100)?, None);
        assert!(Fields::parse(&[sized(b"DPNT", &[])?, end(), end()].concat(), false).is_err());
        Ok(())
    }

    #[test]
    fn preferences_and_missing_values() -> Result<()> {
        for (id, tag, low, high, scale) in TUNING {
            for (v, hit) in [
                (low - 0.00011, true),
                (low - 0.00009, false),
                (low, false),
                (high, false),
                (high + 0.00009, false),
                (high + 0.00011, true),
                (f32::NAN, false),
            ] {
                let raw = [rec(tag.try_into()?, (v * scale).to_bits()), end()].concat();
                let mut obs = Observations::default();
                obs.settings(&Fields::parse(&raw, true)?);
                assert_eq!(obs.hits.iter().any(|row| row.0 == id), hit, "{id} {v}");
                assert_eq!(obs.gaps.contains_key(id), !v.is_finite());
                assert_eq!(obs.gaps.len(), if v.is_finite() { 7 } else { 8 });
            }
        }
        for (top, bottom, hit) in [
            (210f32, None, false),
            (93., None, true),
            (110., Some(111f32), true),
            (210., Some(210.), false),
            (210., Some(93.), true),
        ] {
            let mut bytes = rec(b"GLAS", top.to_bits());
            if let Some(v) = bottom {
                bytes.extend(rec(b"GLAB", v.to_bits()));
            }
            bytes.extend(rec(b"BLSM", u32::from(hit)));
            bytes.extend(end());
            let mut obs = Observations::default();
            obs.settings(&Fields::parse(&bytes, true)?);
            assert_eq!(obs.hits.len(), if hit { 2 } else { 0 });
        }
        Ok(())
    }

    #[test]
    fn timer_gate_light_and_kicker_boundaries() -> Result<()> {
        for (enabled, ms, hit) in [
            (0, 1, false),
            (1, 0, false),
            (1, 1, true),
            (1, 16, true),
            (1, 17, false),
            (1, -1, false),
        ] {
            let bytes = [rec(b"TMON", enabled), rec(b"TMIN", ms as u32), end()].concat();
            let result = short_timer(&Fields::parse(&bytes, false)?);
            assert_eq!(result.is_err(), ms < 0);
            assert_eq!(result.ok().flatten().is_some(), hit);
        }
        for (show, h, hit) in [
            (1, 51f32, true),
            (0, 51., false),
            (1, 55., false),
            (1, -8.8, false),
            (1, f32::INFINITY, false),
        ] {
            let bytes = [
                rec(b"GSUP", show),
                rec(b"GVSB", 1),
                rec(b"HGTH", h.to_bits()),
                rec(b"LGTH", 100f32.to_bits()),
                end(),
            ]
            .concat();
            let result = gate(&Fields::parse(&bytes, false)?);
            assert_eq!(result.is_err(), !h.is_finite());
            assert_eq!(result.ok().flatten().is_some(), hit);
        }
        for (legacy, fall, name, hit) in [
            (0, 0, "ramp", true),
            (0, 1, "ramp", false),
            (1, 0, "ramp", false),
            (0, 0, "", false),
        ] {
            let bytes = [
                rec(b"LEMO", legacy),
                rec(b"FATH", fall),
                sized(b"SURF", &sized_string(name.as_bytes()))?,
                end(),
            ]
            .concat();
            assert_eq!(kicker(&Fields::parse(&bytes, false)?)?.is_some(), hit);
        }
        for v in [-1f32, 0., 1., f32::NAN] {
            let bytes = [rec(b"BWTH", v.to_bits()), end()].concat();
            let result = light(&Fields::parse(&bytes, false)?);
            assert_eq!(result.is_err(), !v.is_finite());
            assert_eq!(result.ok().flatten().is_some(), v < 0.);
        }
        Ok(())
    }

    fn sample(name: &str, ext: &str, channels: u16, route: u8) -> Vec<u8> {
        let mut data = sized_string(name.as_bytes());
        data.extend(sized_string(format!("file.{ext}").as_bytes()));
        data.extend(sized_string(&[]));
        if channels != 0 {
            data.extend(1u16.to_le_bytes());
            data.extend(channels.to_le_bytes());
            data.extend(44100u32.to_le_bytes());
            data.extend([0; 10]);
        }
        data.extend(1024u32.to_le_bytes());
        data.extend([0; 1024]);
        data.push(route);
        data.extend([0; 16]);
        data
    }

    #[test]
    fn metadata_and_script_join() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut file = cfb::create(dir.path().join("generated.vpx"))?;
        file.create_storage("/GameStg")?;
        let mut facts = ScriptFacts::default();
        for (i, (name, ext, channels, route)) in [
            ("Bark", "WAV", 2, 0),
            ("voice", "ogg", 0, 1),
            ("music", "MP3", 0, 0),
            ("ordinary", "flac", 0, 0),
            ("back", "wav", 2, 1),
            ("mono", "wav", 1, 0),
            ("BARK", "wav", 1, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let data = sample(name, ext, channels, route);
            let len = data.len() as u64;
            assert!(sound(&mut Cursor::new(&data), len + 1).is_err());
            assert!(sound(&mut Cursor::new(&data[..data.len() - 1]), len).is_err());
            file.create_stream(format!("/GameStg/Sound{i}"))?
                .write_all(&data)?;
            if i < 6 {
                let call = facts.calls.entry(name.to_ascii_lowercase()).or_default();
                call.first = i + 1;
                call.rapid = (i < 2).then_some(i + 1);
                call.second = (i == 2).then_some(12);
            }
        }
        for count in [6, 7, 8] {
            let raw = [rec(b"SSND", count), end()].concat();
            let fields = Fields::parse(&raw, true)?;
            let scan = |file: &mut _| -> Result<Observations> {
                let mut obs = Observations::default();
                obs.audio(file, &fields, &facts)?;
                Ok(obs)
            };
            let obs = scan(&mut file)?;
            assert_eq!(obs.hits, scan(&mut file)?.hits);
            assert_eq!(obs.gaps.is_empty(), count == 6);
            assert_eq!(obs.hits.len(), if count == 6 { 4 } else { 2 });
            assert!(
                obs.hits
                    .iter()
                    .any(|h| h.0 == "compressed-overlap" && h.3["second_line"] == 12)
            );
            assert_eq!(obs.hits.iter().any(|h| h.0 == "wav-retrigger"), count == 6);
            assert_eq!(
                obs.hits.iter().any(|h| h.0 == "playfield-audio"),
                count == 6
            );
        }
        Ok(())
    }

    fn object(kind: u32, name: &str, tags: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let mut raw = kind.to_le_bytes().to_vec();
        let wide = name
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        raw.extend(sized(b"NAME", &sized_string(&wide))?);
        raw.extend(tags.concat());
        raw.extend(end());
        Ok(raw)
    }

    #[test]
    fn object_inventory_and_profile() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut file = cfb::create(dir.path().join("generated.vpx"))?;
        file.create_storage("/GameStg")?;
        let facts = ScriptFacts {
            uses_pulse: true,
            uses_vpm: true,
            ..Default::default()
        };
        for (i, bytes) in [
            object(
                10,
                "Gate",
                vec![
                    rec(b"TMON", 1),
                    rec(b"TMIN", 16),
                    rec(b"GSUP", 1),
                    rec(b"GVSB", 1),
                    rec(b"LGTH", 100f32.to_bits()),
                    rec(b"HGTH", 51f32.to_bits()),
                ],
            )?,
            object(
                8,
                "Kicker",
                vec![
                    rec(b"TMON", 0),
                    rec(b"LEMO", 0),
                    rec(b"FATH", 0),
                    sized(b"SURF", &sized_string(b"raised"))?,
                ],
            )?,
            object(2, "PUlseTimer", vec![rec(b"TMON", 0)])?,
            object(2, "PinMameTimer", vec![rec(b"TMON", 0)])?,
            object(2, "gate", vec![rec(b"TMON", 0)])?,
        ]
        .into_iter()
        .enumerate()
        {
            file.create_stream(format!("/GameStg/GameItem{i}"))?
                .write_all(&bytes)?;
        }
        for (count, profile, hits) in [(2, 0, 5), (2, 1, 3), (3, 1, 2), (4, 1, 1), (5, 1, 0)] {
            let raw = [rec(b"SEDT", count), rec(b"PHPR", profile), end()].concat();
            let fields = Fields::parse(&raw, true)?;
            let mut obs = Observations::default();
            obs.items(&mut file, &fields, &facts)?;
            assert_eq!(obs.hits.len(), hits);
            assert_eq!(obs.gaps.is_empty(), count < 5);
        }
        let raw = [rec(b"SEDT", 6), end()].concat();
        let mut obs = Observations::default();
        obs.items(&mut file, &Fields::parse(&raw, true)?, &facts)?;
        assert!(obs.gaps.contains_key("missing-vpm-timer"));
        assert!(obs.hits.iter().all(|h| !h.0.starts_with("missing-")));
        Ok(())
    }

    #[test]
    #[ignore = "generated inventory performance measurement"]
    fn benchmark_binary_inventories() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("generated.vpx");
        let mut file = cfb::create(&path)?;
        file.create_storage("/GameStg")?;
        let objects = 5000;
        let sounds = 2000;
        for i in 0..objects {
            let bytes = object(
                2,
                &format!("timer{i}"),
                vec![rec(b"TMON", 1), rec(b"TMIN", 17)],
            )?;
            file.create_stream(format!("/GameStg/GameItem{i}"))?
                .write_all(&bytes)?;
        }
        for i in 0..sounds {
            let bytes = sample(&format!("sound{i}"), "wav", 1, 0);
            file.create_stream(format!("/GameStg/Sound{i}"))?
                .write_all(&bytes)?;
        }
        drop(file);
        let raw = [rec(b"SEDT", objects), rec(b"SSND", sounds), end()].concat();
        let fields = Fields::parse(&raw, true)?;
        let facts = ScriptFacts::default();
        for i in 1..=3 {
            let mut obs = Observations::default();
            let mut file = cfb::open(&path)?;
            let start = std::time::Instant::now();
            obs.items(&mut file, &fields, &facts)?;
            let items = start.elapsed();
            let start = std::time::Instant::now();
            obs.audio(&mut file, &fields, &facts)?;
            eprintln!(
                "Run {i}, {objects} timers {items:?}, {sounds} WAV headers {:?}",
                start.elapsed()
            );
            assert!(obs.hits.is_empty() && obs.gaps.is_empty());
        }
        Ok(())
    }

    #[test]
    fn generated_1080_detector_inventory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("generated.vpx");
        let mut file = cfb::create(&path)?;
        file.create_storage("/GameStg")?;
        file.create_stream("/GameStg/Version")?
            .write_all(&1080u32.to_le_bytes())?;
        let code=b"LoadVPM 1\r\nvpmTimer.PulseSw 1\r\nSub Sw_Hit()\r\nPlaySound \"Bark\"\r\nPlaySound \"Voice\"\r\nEnd Sub\r\n";
        let mut raw = [
            rec(b"SEDT", 4),
            rec(b"SSND", 2),
            rec(b"BLSM", 1),
            rec(b"GLAS", 50f32.to_bits()),
        ]
        .concat();
        for (_, tag, _, _, _) in TUNING {
            raw.extend(rec(tag.try_into()?, 1f32.to_bits()));
        }
        raw.extend(sized(b"CODE", &[])?);
        raw.extend(sized_string(code));
        raw.extend(end());
        file.create_stream("/GameStg/GameData")?.write_all(&raw)?;
        let mut points = vec![rec(b"VSBL", 1)];
        for (x, y) in [(0f32, 0f32), (5., 5.), (5., 0.), (0., 5.)] {
            points.push(sized(b"DPNT", &[])?);
            points.push(sized(
                b"VCEN",
                &[x.to_le_bytes(), y.to_le_bytes()].concat(),
            )?);
            points.push(rec(b"SMTH", 0));
            points.push(end());
        }
        for (i, bytes) in [
            object(
                10,
                "Gate",
                vec![
                    rec(b"TMON", 1),
                    rec(b"TMIN", 16),
                    rec(b"GSUP", 1),
                    rec(b"GVSB", 1),
                    rec(b"LGTH", 100f32.to_bits()),
                    rec(b"HGTH", 51f32.to_bits()),
                ],
            )?,
            object(
                8,
                "Kicker",
                vec![
                    rec(b"TMON", 0),
                    rec(b"LEMO", 0),
                    rec(b"FATH", 0),
                    sized(b"SURF", &sized_string(b"raised"))?,
                ],
            )?,
            object(7, "Light", vec![rec(b"BWTH", (-1f32).to_bits())])?,
            object(0, "Cross", points)?,
        ]
        .into_iter()
        .enumerate()
        {
            file.create_stream(format!("/GameStg/GameItem{i}"))?
                .write_all(&bytes)?;
        }
        file.create_stream("/GameStg/Sound0")?
            .write_all(&sample("Bark", "wav", 2, 0))?;
        file.create_stream("/GameStg/Sound1")?
            .write_all(&sample("Voice", "MP3", 0, 1))?;
        drop(file);
        let original = std::fs::read(&path)?;
        let run = || -> Result<_> {
            let mut out = super::super::Output::default();
            let facts = super::super::script::analyze(std::str::from_utf8(code)?, code, &mut out);
            analyze(&path, Some(&facts), &mut out)?;
            assert!(out.gaps.is_empty());
            Ok(out.hits)
        };
        let hits = run()?;
        assert_eq!(hits, run()?);
        for &id in IDS {
            assert!(hits.keys().any(|(k, _)| k == id), "{id}");
        }
        assert_eq!(hits[&("wav-retrigger".into(), "bark".into())]["line"], 4);
        assert_eq!(
            hits[&("compressed-overlap".into(), "voice".into())]["line"],
            5
        );
        assert_eq!(original, std::fs::read(&path)?);
        let mut file = cfb::open_rw(&path)?;
        file.create_stream("/GameStg/GameItem4")?
            .write_all(&object(2, "PulseTimer", vec![rec(b"TMON", 0)])?)?;
        drop(file);
        let mut out = super::super::Output::default();
        let facts = super::super::script::analyze(std::str::from_utf8(code)?, code, &mut out);
        analyze(&path, Some(&facts), &mut out)?;
        assert!(out.gaps.contains_key("missing-pulse-timer"));
        assert!(!out.hits.keys().any(|(k, _)| k == "missing-pulse-timer"));
        for version in [1081u32, 1090, u32::MAX] {
            let mut file = cfb::open_rw(&path)?;
            file.create_stream("/GameStg/Version")?
                .write_all(&version.to_le_bytes())?;
            drop(file);
            assert!(analyze(&path, None, &mut super::super::Output::default()).is_err());
        }
        Ok(())
    }
}
