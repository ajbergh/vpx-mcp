//! Read-only timer inventory with lexical event-handler candidates.
use crate::{
    change_plan::{self, Fingerprint},
    script_analysis::{self, ScanQuery},
};
use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};
use vpin::vpx::{self, gameitem::GameItemEnum};

const MAX_LIMIT: usize = 100;
const EVENT_PAGE_SIZE: usize = 100;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TimerRow {
    pub index: usize,
    pub name: String,
    pub truncated_name: bool,
    pub enabled: bool,
    pub interval_ms: i32,
    pub backglass: bool,
    pub lexical_timer_event_candidates: usize,
    pub timer_event_owner_candidates: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub analysis_mode: String,
    pub total_timers: usize,
    pub enabled_timers: usize,
    pub entries: Vec<TimerRow>,
    pub next_index: Option<usize>,
    pub limitations: Vec<String>,
}

fn bounded_name(value: &str) -> (String, bool) {
    let mut end = value.len().min(256);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), end < value.len())
}

fn timer_events(path: &Path) -> Result<HashMap<String, (usize, usize)>> {
    let mut matches: HashMap<String, (usize, usize)> = HashMap::new();
    let mut query = ScanQuery {
        limit: Some(EVENT_PAGE_SIZE),
        ..Default::default()
    };
    loop {
        let page = script_analysis::analyze_events(path, &query)?;
        for event in page.entries {
            if event.event_name.eq_ignore_ascii_case("timer") {
                let entry = matches
                    .entry(event.owner_name.to_ascii_lowercase())
                    .or_default();
                entry.0 += 1;
                entry.1 = entry.1.max(event.owner_candidates);
            }
        }
        let Some(next_line) = page.next_line else {
            break;
        };
        if next_line < query.start_line.unwrap_or(1) {
            bail!("Timer event pagination moved backwards");
        }
        query.start_line = Some(next_line);
        query.start_offset = page.next_offset;
    }
    Ok(matches)
}

pub fn audit(path: &Path, query: &Query) -> Result<Report> {
    let limit = query.limit.unwrap_or(50);
    if !(1..=MAX_LIMIT).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let source = change_plan::fingerprint(path)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems()?;
    let events = timer_events(path)?;

    let timers: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            GameItemEnum::Timer(timer) => Some((index, timer)),
            _ => None,
        })
        .collect();
    let total_timers = timers.len();
    let enabled_timers = timers
        .iter()
        .filter(|(_, timer)| timer.timer.is_enabled)
        .count();
    let start = query.start_index.unwrap_or(0);
    let mut entries = Vec::new();
    let mut next_index = None;
    for (ordinal, (index, timer)) in timers.iter().enumerate().skip(start) {
        if entries.len() == limit {
            next_index = Some(ordinal);
            break;
        }
        let (name, truncated_name) = bounded_name(&timer.name);
        let event_summary = if truncated_name {
            None
        } else {
            events.get(&name.to_ascii_lowercase()).copied()
        };
        entries.push(TimerRow {
            index: *index,
            name,
            truncated_name,
            enabled: timer.timer.is_enabled,
            interval_ms: timer.timer.interval,
            backglass: timer.backglass,
            lexical_timer_event_candidates: event_summary.map_or(0, |(count, _)| count),
            timer_event_owner_candidates: event_summary.map(|(_, owners)| owners),
        });
    }
    drop(file);
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during timer audit");
    }

    Ok(Report {
        schema_version: 1,
        source,
        analysis_mode: "lexical_candidates".into(),
        total_timers,
        enabled_timers,
        entries,
        next_index,
        limitations: vec![
            "Stored enabled state and interval do not establish actual timer scheduling or performance.".into(),
            "Timer event entries are lexical name-based candidates only; they do not prove execution, reachability, uniqueness, or runtime behavior.".into(),
            "Dynamic calls, generated names, and external dependencies are not resolved.".into(),
            "This audit is read-only and does not execute or modify table scripts.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, timer::Timer};

    #[test]
    fn reports_stored_timer_fields_and_lexical_event_candidates() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("timers.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut timer = Timer::default();
        timer.name = "LampTimer".into();
        timer.timer.is_enabled = true;
        timer.timer.interval = 25;
        table.add_game_item(GameItemEnum::Timer(timer));
        let mut backglass_timer = Timer::default();
        backglass_timer.name = "BackglassTimer".into();
        backglass_timer.backglass = true;
        backglass_timer.timer.interval = 200;
        table.add_game_item(GameItemEnum::Timer(backglass_timer));
        table.gamedata.code.string = "Sub LampTimer_Timer()\r\nEnd Sub\r\n".into();
        vpx::write(&path, &table)?;

        let source = change_plan::fingerprint(&path)?;
        let report = audit(&path, &Query::default())?;
        assert_eq!(report.source, source);
        assert_eq!(report.total_timers, 2);
        assert_eq!(report.enabled_timers, 1);
        assert_eq!(report.entries[0].interval_ms, 25);
        assert_eq!(report.entries[0].lexical_timer_event_candidates, 1);
        assert_eq!(report.entries[0].timer_event_owner_candidates, Some(1));
        let first = audit(
            &path,
            &Query {
                start_index: Some(0),
                limit: Some(1),
            },
        )?;
        assert_eq!(first.entries.len(), 1);
        assert_eq!(first.next_index, Some(1));
        let second = audit(
            &path,
            &Query {
                start_index: first.next_index,
                limit: Some(1),
            },
        )?;
        assert_eq!(second.entries[0].name, "BackglassTimer");
        assert!(second.entries[0].backglass);
        assert_eq!(second.next_index, None);
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }

    #[test]
    fn validates_page_limit() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("empty.vpx");
        vpx::new_minimal_vpx(&path)?;
        assert!(
            audit(
                &path,
                &Query {
                    start_index: None,
                    limit: Some(0)
                }
            )
            .is_err()
        );
        Ok(())
    }
}
