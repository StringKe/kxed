//! 核验 observability README 表格告警条数等于规则文件中的 alert 数，且每条 alert 在对应 `*.test.yaml` 中均有 `alertname` 用例。

use super::markdown::outline;
use super::{read, Tracked};
use crate::code_shape::naming::exceptions::ALERTS;
use anyhow::{Context, Result};
use serde_norway::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const DIR: &str = "deploy/observability";
pub const README: &str = "deploy/observability/README.md";
const COUNT_COLUMN: &str = "告警数";
const ALERT_PREFIX: &str = "Kxed";
/// `docs/maintainers/NAMING.md` 第 7 节的告警状态词表。
#[rustfmt::skip]
const STATES: &[&str] = &[
    "Failed", "Rejected", "Dropped", "Stalled", "Retired", "Reaped", "Skipped", "Cancelled",
    "Forced", "Settled", "Released", "Jumped", "Panicked", "Skewed", "Mismatched", "DeadLettered",
    "Declined", "Failing", "RatioHigh", "RatioCritical", "LatencyHigh", "LagHigh", "WaitHigh",
    "Sustained", "Saturated", "Stuck", "Growing", "ProcessLocal", "NotReady", "Unavailable",
    "Degraded", "Undersized", "OverCapacity", "NeverPrimed", "Down", "Absent", "Mismatch",
    "Silent", "NearLimit",
];

pub fn check(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut rules = BTreeMap::new();
    let mut expressions = BTreeMap::new();
    let mut tests = BTreeMap::new();
    for name in tracked
        .files_in(DIR)
        .into_iter()
        .filter(|name| name.ends_with(".yaml"))
    {
        let path = format!("{DIR}/{name}");
        let value: Value = serde_norway::from_str(&read(root, &path)?)
            .with_context(|| format!("{path} is not YAML"))?;
        if name.ends_with(".test.yaml") {
            tests.insert(name, value);
        } else {
            let alerts = alert_rules(&value);
            if !alerts.is_empty() {
                rules.insert(
                    name.clone(),
                    alerts.iter().map(|(alert, _)| alert.clone()).collect(),
                );
                expressions.insert(name, alerts);
            }
        }
    }
    let mut failures = compare(&read(root, README)?, &rules, &tests);
    failures.extend(names(&expressions));
    Ok(failures)
}

/// 告警名是 `Kxed<域><主语><状态>`，状态取词表；`increase(..) > 0` 的一次性事件以过去分词结尾（`docs/maintainers/NAMING.md` 第 7 节）。
pub fn names(rules: &BTreeMap<String, Vec<(String, String)>>) -> Vec<String> {
    let mut failures = Vec::new();
    for (file, alerts) in rules {
        for (alert, expr) in alerts
            .iter()
            .filter(|(alert, _)| !ALERTS.contains(&alert.as_str()))
        {
            let body = alert.strip_prefix(ALERT_PREFIX).unwrap_or_default();
            let shaped = body.starts_with(|character: char| character.is_ascii_uppercase())
                && body
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric());
            if !shaped {
                failures.push(format!("{DIR}/{file}: alert {alert} is not named {ALERT_PREFIX}<Domain><Subject><State>"));
                continue;
            }
            if !STATES.iter().any(|state| body.ends_with(state)) {
                failures.push(format!("{DIR}/{file}: alert {alert} does not end with a state word listed in docs/maintainers/NAMING.md section 7"));
            }
            let last = body
                .rfind(|character: char| character.is_ascii_uppercase())
                .map_or(body, |at| &body[at..]);
            if counts_events(expr) && !last.ends_with("ed") {
                failures.push(format!("{DIR}/{file}: alert {alert} fires on increase(..) > 0, so it ends with a past participle such as Failed or Dropped"));
            }
        }
    }
    failures
}

/// 表达式里有一处 `increase(..)` 紧跟（可隔着外层右括号）`> 0`。
fn counts_events(expr: &str) -> bool {
    expr.match_indices("increase(").any(|(start, call)| {
        let mut depth = 0usize;
        let rest = &expr[start + call.len() - 1..];
        let Some(end) = rest.char_indices().find_map(|(at, character)| {
            match character {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        }) else {
            return false;
        };
        rest[end + 1..]
            .trim_start_matches(|character: char| character == ')' || character.is_whitespace())
            .strip_prefix("> 0")
            .is_some_and(|after| {
                !after.starts_with(|character: char| character == '.' || character.is_ascii_digit())
            })
    })
}

pub fn compare(
    readme: &str,
    rules: &BTreeMap<String, Vec<String>>,
    tests: &BTreeMap<String, Value>,
) -> Vec<String> {
    let documented = documented_counts(readme);
    let mut failures = Vec::new();
    for (file, alerts) in rules {
        match documented.get(file) {
            None => failures.push(format!("{README} has no {COUNT_COLUMN} row for {file}")),
            Some((line, count)) if *count != Some(alerts.len()) => {
                failures.push(format!(
                    "{README}:{line}: {file} has {} alerts but the table says {}",
                    alerts.len(),
                    count.map_or("no number".to_owned(), |count| count.to_string())
                ));
            }
            Some(_) => {}
        }
        let tested: BTreeSet<&str> = tests
            .values()
            .filter(|test| loads(test, file))
            .flat_map(tested_alerts)
            .collect();
        for alert in alerts
            .iter()
            .filter(|alert| !tested.contains(alert.as_str()))
        {
            failures.push(format!("{DIR}/{file}: alert {alert} has no alertname case in a *.test.yaml that loads {file}"));
        }
    }
    for file in documented.keys().filter(|file| !rules.contains_key(*file)) {
        failures.push(format!(
            "{README} counts alerts of {file}, which has no alert rules"
        ));
    }
    failures
}

#[cfg(test)]
pub fn alert_names(rules: &Value) -> Vec<String> {
    alert_rules(rules)
        .into_iter()
        .map(|(alert, _)| alert)
        .collect()
}

/// （告警名, 表达式）。
pub fn alert_rules(rules: &Value) -> Vec<(String, String)> {
    let groups = rules
        .get("groups")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten();
    groups
        .filter_map(|group| group.get("rules")?.as_sequence())
        .flatten()
        .filter_map(|rule| {
            let alert = rule.get("alert")?.as_str()?.to_owned();
            let expr = rule.get("expr").and_then(Value::as_str).unwrap_or_default();
            Some((alert, expr.to_owned()))
        })
        .collect()
}

fn loads(test: &Value, file: &str) -> bool {
    test.get("rule_files")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .any(|entry| entry.as_str() == Some(file))
}

fn tested_alerts(test: &Value) -> impl Iterator<Item = &str> {
    let cases = test
        .get("tests")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten();
    cases
        .filter_map(|case| case.get("alert_rule_test")?.as_sequence())
        .flatten()
        .filter_map(|case| case.get("alertname")?.as_str())
}

/// 含「告警数」列的表格：规则文件名 -> （行号, 解析出的条数）。
fn documented_counts(readme: &str) -> BTreeMap<String, (usize, Option<usize>)> {
    let mut counts = BTreeMap::new();
    for table in outline(readme).tables {
        let Some(column) = table
            .head
            .iter()
            .position(|cell| cell.text.trim() == COUNT_COLUMN)
        else {
            continue;
        };
        for row in &table.rows {
            let Some(file) = row.cells.first().and_then(|cell| cell.code.first()) else {
                continue;
            };
            let count = row.cells.get(column).and_then(|cell| number(&cell.text));
            counts.insert(file.clone(), (row.line, count));
        }
    }
    counts
}

/// 开头的阿拉伯数字或 99 以内的中文数词，例如 `14`、`十一条`、`三十二条`。
pub fn number(text: &str) -> Option<usize> {
    let text = text.trim();
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        return digits.parse().ok();
    }
    let value = |character: char| {
        "零一二三四五六七八九"
            .find(character)
            .map(|index| index / '一'.len_utf8())
            .or((character == '两').then_some(2))
    };
    let mut characters = text.chars().peekable();
    let tens = match (
        characters.peek().copied().and_then(value),
        text.starts_with('十'),
    ) {
        (_, true) => 1,
        (Some(digit), false) => {
            characters.next();
            if characters.peek() != Some(&'十') {
                return Some(digit);
            }
            digit
        }
        (None, false) => return None,
    };
    characters.next();
    let ones = characters.peek().copied().and_then(value).unwrap_or(0);
    Some(tens * 10 + ones)
}
