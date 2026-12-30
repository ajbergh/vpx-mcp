//! Bounded lexical evidence, not a VBScript interpreter or semantic parser.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};
use vpin::vpx;

const MAX_SCRIPT: usize = 8 * 1024 * 1024;
const MAX_STATEMENT_TOKENS: usize = 4096;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Page<T> {
    pub schema_version: u32,
    pub analysis_mode: String,
    pub total_matches: usize,
    pub entries: Vec<T>,
    /// Repeat with this source line, keeping the same query and unchanged table.
    pub next_line: Option<usize>,
    /// If a single physical line contains more matches than the page limit,
    /// resume with next_offset (zero-based match offset on next_line).
    pub next_offset: Option<usize>,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScanQuery {
    pub start_line: Option<usize>,
    pub start_offset: Option<usize>,
    pub limit: Option<usize>,
}

impl ScanQuery {
    fn validate(&self) -> Result<()> {
        if self.start_line.unwrap_or(1) == 0 || !(1..=100).contains(&self.limit.unwrap_or(50)) {
            bail!("start_line must be >=1; limit must be 1–100");
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Procedure {
    pub line: usize,
    pub name: String,
    pub kind: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    pub line: usize,
    pub procedure: String,
    pub owner_name: String,
    pub event_name: String,
    /// Number of case-insensitive matches in stored object/collection/table names.
    pub owner_candidates: usize,
    pub owner_kind: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Dependency {
    pub line: usize,
    pub api: String,
    pub category: String,
    /// First simple literal argument, when recognized; no expression evaluation.
    pub literal: Option<String>,
    pub literal_kind: Option<String>,
    pub truncated: bool,
}

struct Collector<'a, T> {
    q: &'a ScanQuery,
    page: Page<T>,
    last_line: usize,
    line_offset: usize,
}

impl<'a, T> Collector<'a, T> {
    fn new(q: &'a ScanQuery) -> Self {
        Self {
            q,
            page: Page {
                schema_version: 1,
                analysis_mode: "lexical_candidates".into(),
                total_matches: 0,
                entries: Vec::new(),
                next_line: None,
                next_offset: None,
            },
            last_line: 0,
            line_offset: 0,
        }
    }

    fn push(&mut self, line: usize, value: T) {
        self.page.total_matches += 1;
        if line == self.last_line {
            self.line_offset += 1;
        } else {
            self.last_line = line;
            self.line_offset = 0;
        }
        let start = self.q.start_line.unwrap_or(1);
        if line < start || (line == start && self.line_offset < self.q.start_offset.unwrap_or(0)) {
            return;
        }
        if self.page.entries.len() >= self.q.limit.unwrap_or(50) {
            if self.page.next_line.is_none() {
                self.page.next_line = Some(line);
                self.page.next_offset = Some(self.line_offset);
            }
            return;
        }
        self.page.entries.push(value);
    }
}

#[derive(Debug, PartialEq, Clone)]
pub(crate) enum Token<'a> {
    Word(&'a str),
    Number(&'a str),
    Quoted(String),
    Symbol(u8),
    Unterminated,
    Other,
}

fn word<'a>(token: Option<&Token<'a>>) -> Option<&'a str> {
    match token {
        Some(Token::Word(s)) => Some(*s),
        _ => None,
    }
}

fn keyword(token: Option<&Token<'_>>, key: &str) -> bool {
    word(token).is_some_and(|s| s.eq_ignore_ascii_case(key))
}

fn symbol(token: Option<&Token<'_>>, value: u8) -> bool {
    matches!(token, Some(Token::Symbol(s)) if *s == value)
}

fn bounded(s: &str, truncated: &mut bool) -> String {
    let mut end = s.len().min(256);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < s.len();
    s[..end].to_owned()
}

/// Scan statements without treating comments or quoted text as executable tokens.
/// Colon separators and explicit whitespace-underscore continuations are supported.
/// All emitted findings use the first physical line of their logical statement.
fn scan<'a>(source: &'a str, visit: impl FnMut(usize, &[Token<'a>])) -> Result<()> {
    scan_statements(source, visit).map(|_| ())
}

/// Like `scan_statements`, but reports each token with its absolute byte span in
/// `source`. Used by planners that rewrite a token in place.
pub(crate) fn scan_statements_offsets<'a>(
    source: &'a str,
    visit: impl FnMut(usize, &[(Token<'a>, usize, usize)]),
) -> Result<bool> {
    scan_statements_core(source, visit, |_, _| {}, true)
}

/// Like `scan_statements_offsets`, but reports statements that exceed the
/// per-statement token budget through `on_oversized(line, absolute byte
/// offset)` and skips the rest of that statement instead of aborting the whole
/// scan. This keeps a single huge valid statement from failing an entire lint.
pub(crate) fn scan_statements_with_limits<'a>(
    source: &'a str,
    visit: impl FnMut(usize, &[(Token<'a>, usize, usize)]),
    on_oversized: impl FnMut(usize, usize),
) -> Result<bool> {
    scan_statements_core(source, visit, on_oversized, false)
}

/// Token-slice variant of `scan_statements_with_limits` for bounded lint
/// passes that must keep scanning after an oversized statement.
pub(crate) fn scan_statements_bounded<'a>(
    source: &'a str,
    mut visit: impl FnMut(usize, &[Token<'a>]),
    on_oversized: impl FnMut(usize, usize),
) -> Result<bool> {
    let mut owned: Vec<Token<'a>> = Vec::new();
    scan_statements_core(
        source,
        |line, tokens| {
            owned.clear();
            owned.extend(tokens.iter().map(|(token, _, _)| token.clone()));
            visit(line, &owned);
        },
        on_oversized,
        false,
    )
}

fn scan_statements_core<'a>(
    source: &'a str,
    mut visit: impl FnMut(usize, &[(Token<'a>, usize, usize)]),
    mut on_oversized: impl FnMut(usize, usize),
    fail_oversized: bool,
) -> Result<bool> {
    if source.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let mut tokens: Vec<(Token<'a>, usize, usize)> = Vec::new();
    let mut statement_line = 1;
    let mut line_start = 0usize;
    let mut line_no = 0usize;
    let mut discard_statement = false;
    for chunk in source.split_inclusive('\n') {
        line_no += 1;
        let had_newline = chunk.ends_with('\n');
        let mut line = chunk;
        if had_newline {
            line = &line[..line.len() - 1];
            if line.ends_with('\r') {
                line = &line[..line.len() - 1];
            }
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        if line_start == 0 && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            i = 3;
        }
        let mut continued = false;
        while i < bytes.len() {
            if discard_statement {
                let b = bytes[i];
                if b == b'\'' {
                    break;
                }
                if b == b'"' {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'"' {
                            i += 1;
                            if i < bytes.len() && bytes[i] == b'"' {
                                i += 1;
                            } else {
                                break;
                            }
                        } else {
                            i += 1;
                        }
                    }
                    continue;
                }
                if b == b'_'
                    && i > 0
                    && bytes[i - 1].is_ascii_whitespace()
                    && bytes[i + 1..].iter().all(u8::is_ascii_whitespace)
                {
                    continued = true;
                    break;
                }
                if b == b':' && bytes.get(i + 1) != Some(&b'=') {
                    discard_statement = false;
                    i += 1;
                    continue;
                }
                i += 1;
                continue;
            }
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if b == b'\'' {
                break;
            }
            // `:=` is a named-argument marker, not a statement separator.
            if b == b':' && bytes.get(i + 1) != Some(&b'=') {
                if !tokens.is_empty() {
                    visit(statement_line, &tokens);
                    tokens.clear();
                }
                i += 1;
                continue;
            }
            if b == b'_'
                && i > 0
                && bytes[i - 1].is_ascii_whitespace()
                && bytes[i + 1..].iter().all(u8::is_ascii_whitespace)
            {
                continued = true;
                break;
            }
            if tokens.is_empty() {
                statement_line = line_no;
            }
            let token_start = i;
            let token = if b == b'"' {
                i += 1;
                let mut value = String::new();
                let mut start = i;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] != b'"' {
                        i += 1;
                        continue;
                    }
                    value.push_str(&line[start..i]);
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'"' {
                        value.push('"');
                        i += 1;
                        start = i;
                    } else {
                        closed = true;
                        break;
                    }
                }
                if closed {
                    Token::Quoted(value)
                } else {
                    Token::Unterminated
                }
            } else if b == b'&'
                && bytes.get(i + 1).is_some_and(|base| {
                    matches!(base, b'H' | b'h' | b'O' | b'o')
                        && bytes.get(i + 2).is_some_and(|digit| {
                            if matches!(base, b'O' | b'o') {
                                matches!(digit, b'0'..=b'7')
                            } else {
                                digit.is_ascii_hexdigit()
                            }
                        })
                })
            {
                let start = i;
                let octal = matches!(bytes[i + 1], b'O' | b'o');
                i += 2;
                while i < bytes.len() {
                    let c = bytes[i];
                    let valid = if octal {
                        matches!(c, b'0'..=b'7')
                    } else {
                        c.is_ascii_hexdigit()
                    };
                    if !valid {
                        break;
                    }
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'&' {
                    i += 1;
                }
                Token::Number(&line[start..i])
            } else if b.is_ascii_alphabetic() || b == b'_' {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let s = &line[start..i];
                if s.eq_ignore_ascii_case("rem")
                    && (tokens.is_empty()
                        || keyword(tokens.last().map(|(token, _, _)| token), "then")
                        || keyword(tokens.last().map(|(token, _, _)| token), "else"))
                {
                    break;
                }
                Token::Word(s)
            } else if b.is_ascii_digit()
                || (b == b'.' && bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit()))
            {
                let start = i;
                let mut integer_literal = b != b'.';
                if b == b'.' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b'.' {
                        integer_literal = false;
                        i += 1;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                if i < bytes.len() && matches!(bytes[i], b'E' | b'e') {
                    let mut exponent = i + 1;
                    if exponent < bytes.len() && matches!(bytes[exponent], b'+' | b'-') {
                        exponent += 1;
                    }
                    if exponent < bytes.len() && bytes[exponent].is_ascii_digit() {
                        integer_literal = false;
                        i = exponent;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                if integer_literal && i < bytes.len() && bytes[i] == b'&' {
                    i += 1;
                }
                Token::Number(&line[start..i])
            } else {
                i += 1;
                if b.is_ascii() {
                    Token::Symbol(b)
                } else {
                    Token::Other
                }
            };
            if tokens.len() >= MAX_STATEMENT_TOKENS {
                if fail_oversized {
                    bail!("Script statement exceeds token limit");
                }
                on_oversized(statement_line, line_start + token_start);
                tokens.clear();
                discard_statement = true;
                continue;
            }
            tokens.push((token, line_start + token_start, line_start + i));
        }
        if !continued {
            if discard_statement {
                discard_statement = false;
            }
            if !tokens.is_empty() {
                visit(statement_line, &tokens);
                tokens.clear();
            }
        }
        line_start += chunk.len();
    }
    if !tokens.is_empty() {
        visit(statement_line, &tokens);
        return Ok(false);
    }
    Ok(!discard_statement)
}

/// Return false if EOF interrupts a continued statement. Existing lexical
/// consumers still receive that final statement for backwards compatibility.
pub(crate) fn scan_statements<'a>(
    source: &'a str,
    mut visit: impl FnMut(usize, &[Token<'a>]),
) -> Result<bool> {
    let mut owned: Vec<Token<'a>> = Vec::new();
    scan_statements_offsets(source, |line, tokens| {
        owned.clear();
        owned.extend(tokens.iter().map(|(token, _, _)| token.clone()));
        visit(line, &owned);
    })
}

pub(crate) fn declaration<'a>(tokens: &[Token<'a>]) -> Option<(&'a str, &'static str)> {
    let mut i = 0;
    while ["public", "private", "default", "static"]
        .iter()
        .any(|s| keyword(tokens.get(i), s))
    {
        i += 1;
    }
    let kind = if keyword(tokens.get(i), "sub") {
        "sub"
    } else if keyword(tokens.get(i), "function") {
        "function"
    } else if keyword(tokens.get(i), "property") {
        i += 1;
        if keyword(tokens.get(i), "get") {
            "property_get"
        } else if keyword(tokens.get(i), "let") {
            "property_let"
        } else if keyword(tokens.get(i), "set") {
            "property_set"
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some((word(tokens.get(i + 1))?, kind))
}

fn procedures(source: &str, q: &ScanQuery) -> Result<Page<Procedure>> {
    q.validate()?;
    let mut c = Collector::new(q);
    scan(source, |line, tokens| {
        if let Some((name, kind)) = declaration(tokens) {
            let mut truncated = false;
            c.push(
                line,
                Procedure {
                    line,
                    name: bounded(name, &mut truncated),
                    kind: kind.into(),
                    truncated,
                },
            );
        }
    })?;
    Ok(c.page)
}

#[derive(Default)]
struct Owners {
    // (count, kind of first candidate); duplicates remain ambiguous.
    names: HashMap<String, (usize, &'static str)>,
}
impl Owners {
    fn add(&mut self, name: &str, kind: &'static str) {
        if !name.is_empty() {
            let entry = self
                .names
                .entry(name.to_ascii_lowercase())
                .or_insert((0, kind));
            entry.0 += 1;
        }
    }
    fn get(&self, name: &str) -> (usize, &'static str) {
        match self.names.get(&name.to_ascii_lowercase()) {
            Some((1, kind)) => (1, *kind),
            Some((n, _)) => (*n, "ambiguous"),
            None => (0, "not_found_in_catalog"),
        }
    }
}

fn event_suffix(s: &str) -> bool {
    [
        "init",
        "exit",
        "keydown",
        "keyup",
        "hit",
        "unhit",
        "timer",
        "animate",
        "slingshot",
        "spin",
        "eos",
        "bos",
        "limit",
        "paused",
        "unpaused",
    ]
    .iter()
    .any(|e| s.eq_ignore_ascii_case(e))
}

fn events(source: &str, owners: &Owners, q: &ScanQuery) -> Result<Page<Event>> {
    q.validate()?;
    let mut c = Collector::new(q);
    scan(source, |line, tokens| {
        let Some((name, "sub")) = declaration(tokens) else {
            return;
        };
        let Some((owner, event)) = name.rsplit_once('_') else {
            return;
        };
        if owner.is_empty() || event.is_empty() {
            return;
        }
        let (count, kind) = owners.get(owner);
        if count == 0 && !event_suffix(event) {
            return;
        }
        let mut truncated = false;
        c.push(
            line,
            Event {
                line,
                procedure: bounded(name, &mut truncated),
                owner_name: bounded(owner, &mut truncated),
                event_name: bounded(event, &mut truncated),
                owner_candidates: count,
                owner_kind: kind.into(),
                truncated,
            },
        );
    })?;
    Ok(c.page)
}

fn api_category(api: &str) -> Option<&'static str> {
    const APIS: &[(&str, &str)] = &[
        ("CreateObject", "com_activation"),
        ("GetObject", "com_or_file_binding"),
        ("PlaySound", "sound"),
        ("StopSound", "sound"),
        ("PlayMusic", "music"),
        ("DOF", "dof"),
        ("LoadVPM", "pinmame_hint"),
        ("GetTextFile", "external_script_hint"),
        ("Execute", "dynamic_code"),
        ("ExecuteGlobal", "dynamic_code"),
    ];
    APIS.iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(api))
        .map(|(_, c)| *c)
}

fn component(api: &str, value: &str, fallback: &'static str) -> &'static str {
    if !api.eq_ignore_ascii_case("CreateObject") {
        return fallback;
    }
    let value = value.to_ascii_lowercase();
    if value.starts_with("vpinmame.") {
        "pinmame"
    } else if value.starts_with("b2s.") {
        "b2s"
    } else if value.starts_with("flexdmd.") {
        "flexdmd"
    } else if value.starts_with("ultradmd.") {
        "ultradmd"
    } else if value.starts_with("directoutput.") {
        "dof"
    } else {
        fallback
    }
}

fn first_literal<'a>(
    tokens: &'a [Token<'_>],
    index: usize,
) -> (Option<&'a str>, Option<&'static str>) {
    let mut i = index + 1;
    if symbol(tokens.get(i), b'(') {
        i += 1;
    }
    let value = match tokens.get(i) {
        Some(Token::Quoted(s)) => (Some(s.as_str()), Some("string")),
        Some(Token::Number(s)) => (Some(*s), Some("decimal_integer")),
        _ => (None, None),
    };
    // Do not turn a prefix of an expression into a claimed literal argument.
    if tokens.get(i + 1).is_none()
        || symbol(tokens.get(i + 1), b',')
        || symbol(tokens.get(i + 1), b')')
    {
        value
    } else {
        (None, None)
    }
}

fn visit_calls(
    tokens: &[Token<'_>],
    mut visit: impl FnMut(&str, &str, Option<&str>, Option<&str>),
) {
    if declaration(tokens).is_some() {
        return;
    }
    for (i, token) in tokens.iter().enumerate() {
        let Some(api) = word(Some(token)) else {
            continue;
        };
        let Some(category) = api_category(api) else {
            continue;
        };
        if symbol(tokens.get(i + 1), b'=')
            || tokens.get(i + 1).is_none()
            || keyword(tokens.first(), "dim")
            || keyword(tokens.first(), "const")
            || keyword(tokens.first(), "redim")
            || keyword(tokens.first(), "end")
        {
            continue;
        }
        let (value, literal_kind) = first_literal(tokens, i);
        let category = value.map_or(category, |v| component(api, v, category));
        visit(api, category, value, literal_kind);
    }
}

pub(crate) fn dependencies(source: &str, q: &ScanQuery) -> Result<Page<Dependency>> {
    q.validate()?;
    let mut c = Collector::new(q);
    scan(source, |line, tokens| {
        visit_calls(tokens, |api, category, value, literal_kind| {
            let mut truncated = false;
            c.push(
                line,
                Dependency {
                    line,
                    api: bounded(api, &mut truncated),
                    category: category.into(),
                    literal: value.map(|v| bounded(v, &mut truncated)),
                    literal_kind: literal_kind.map(str::to_owned),
                    truncated,
                },
            );
        });
    })?;
    Ok(c.page)
}

/// Untruncated evidence for the unified graph. All strings are borrowed for the
/// duration of the callback; the graph owns only its bounded result page.
pub(crate) enum Link<'a> {
    EventOwner {
        procedure: &'a str,
        owner: &'a str,
        event: &'a str,
    },
    MemberReceiver {
        receiver: &'a str,
        member: &'a str,
    },
    Api {
        api: &'a str,
        category: &'a str,
        literal: Option<&'a str>,
        literal_kind: Option<&'a str>,
    },
}

pub(crate) fn visit_links(
    source: &str,
    mut visit: impl FnMut(usize, &str, Link<'_>),
) -> Result<()> {
    let mut procedure = None;
    scan(source, |line, tokens| {
        if let Some((name, kind)) = declaration(tokens) {
            procedure = Some(name);
            if kind == "sub" {
                if let Some((owner, event)) = name.rsplit_once('_') {
                    if !owner.is_empty() && !event.is_empty() {
                        visit(
                            line,
                            name,
                            Link::EventOwner {
                                procedure: name,
                                owner,
                                event,
                            },
                        );
                    }
                }
            }
            return;
        }
        if keyword(tokens.first(), "end")
            && ["sub", "function", "property"]
                .iter()
                .any(|k| keyword(tokens.get(1), k))
        {
            procedure = None;
            return;
        }
        let scope = procedure.unwrap_or("<script>");
        for (i, token) in tokens.iter().enumerate() {
            let Some(receiver) = word(Some(token)) else {
                continue;
            };
            // Only explicit unqualified receiver.member; never infer With/aliases.
            if i > 0 && symbol(tokens.get(i - 1), b'.') {
                continue;
            }
            if !symbol(tokens.get(i + 1), b'.') {
                continue;
            }
            if let Some(member) = word(tokens.get(i + 2)) {
                visit(line, scope, Link::MemberReceiver { receiver, member });
            }
        }
        visit_calls(tokens, |api, category, literal, literal_kind| {
            visit(
                line,
                scope,
                Link::Api {
                    api,
                    category,
                    literal,
                    literal_kind,
                },
            );
        });
    })
}

pub(crate) fn common_event_suffix(s: &str) -> bool {
    event_suffix(s)
}

pub fn list_procedures(path: &Path, q: &ScanQuery) -> Result<Page<Procedure>> {
    q.validate()?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    procedures(&file.read_gamedata()?.code.string, q)
}

pub fn analyze_dependencies(path: &Path, q: &ScanQuery) -> Result<Page<Dependency>> {
    q.validate()?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    dependencies(&file.read_gamedata()?.code.string, q)
}

pub fn analyze_events(path: &Path, q: &ScanQuery) -> Result<Page<Event>> {
    q.validate()?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    if data.code.string.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let mut owners = Owners::default();
    owners.add(&data.name, "table");
    for item in file.read_gameitems()? {
        owners.add(item.name(), "game_item");
    }
    for c in file.read_collections()? {
        owners.add(&c.name, "collection");
    }
    events(&data.code.string, &owners, q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_comments_strings_and_continuation() -> Result<()> {
        let s = "Rem Sub Fake()\r\n' Sub Fake2()\r\nPrivate Sub Left_Flipper_Hit(): x = \"Sub Nope()\": End Sub\r\nPublic Function _\r\n Calc(x)\r\nEnd Function\r\nProperty Get Value()\r\n";
        let p = procedures(s, &ScanQuery::default())?;
        assert_eq!(p.total_matches, 3);
        assert_eq!(p.entries[0].name, "Left_Flipper_Hit");
        assert_eq!(p.entries[1].line, 4);
        assert_eq!(p.entries[2].kind, "property_get");
        Ok(())
    }

    #[test]
    fn dependency_literals_and_same_line_paging() -> Result<()> {
        let s = "x = \"DOF 99\": Rem PlaySound \"fake\"\nSet d = CreateObject(\"FlexDMD.FlexDMD\"): DOF 101, DOFOn: PlaySound \"a\"\"b\"\nPlaySound \"prefix\" & id\nCall PlayMusic( _\n \"song.mp3\")\n";
        let q = ScanQuery {
            limit: Some(2),
            ..Default::default()
        };
        let p = dependencies(s, &q)?;
        assert_eq!(p.total_matches, 5);
        assert_eq!(p.entries[0].category, "flexdmd");
        assert_eq!(p.entries[1].literal.as_deref(), Some("101"));
        assert_eq!(p.next_line, Some(2));
        assert_eq!(p.next_offset, Some(2));
        let q = ScanQuery {
            start_line: p.next_line,
            start_offset: p.next_offset,
            limit: Some(3),
        };
        let p = dependencies(s, &q)?;
        assert_eq!(p.entries[0].literal.as_deref(), Some("a\"b"));
        assert_eq!(p.entries[1].literal, None);
        assert_eq!(p.entries[2].line, 4);
        assert_eq!(p.next_line, None);
        Ok(())
    }

    #[test]
    fn event_candidates_distinguish_unknown_and_duplicate_owners() -> Result<()> {
        let mut owners = Owners::default();
        owners.add("Left_Flipper", "game_item");
        owners.add("left_flipper", "collection");
        let s = "Sub Left_Flipper_Hit()\nEnd Sub\nSub Unknown_Timer()\nEnd Sub\nSub Utility_Helper()\nEnd Sub";
        let p = events(s, &owners, &ScanQuery::default())?;
        assert_eq!(p.total_matches, 2);
        assert_eq!(p.entries[0].owner_candidates, 2);
        assert_eq!(p.entries[1].owner_kind, "not_found_in_catalog");
        Ok(())
    }

    #[test]
    fn numeric_literals_and_named_arg_colons_lex_as_units() -> Result<()> {
        let source = "x = &HFF0000 : y = &Hff : z = &O17 : a = 1E3 : b = 1.5E+3 : c = &H00FFFFFF& : d = 123& : MsgBox Prompt:=\"x\"";
        let mut numbers = Vec::new();
        let mut statements = 0usize;
        scan_statements(source, |_, tokens| {
            statements += 1;
            for token in tokens {
                if let Token::Number(value) = token {
                    numbers.push((*value).to_string());
                }
            }
        })?;
        assert_eq!(
            numbers,
            [
                "&HFF0000",
                "&Hff",
                "&O17",
                "1E3",
                "1.5E+3",
                "&H00FFFFFF&",
                "123&"
            ]
        );
        assert_eq!(statements, 8);
        Ok(())
    }

    #[test]
    fn generated_table_is_read_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("script.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Sub Test_Hit()\n PlaySound \"Bell\"\nEnd Sub".into());
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        assert_eq!(
            list_procedures(&path, &ScanQuery::default())?.total_matches,
            1
        );
        assert_eq!(
            analyze_dependencies(&path, &ScanQuery::default())?.entries[0]
                .literal
                .as_deref(),
            Some("Bell")
        );
        assert_eq!(
            analyze_events(&path, &ScanQuery::default())?.total_matches,
            1
        );
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }
}
