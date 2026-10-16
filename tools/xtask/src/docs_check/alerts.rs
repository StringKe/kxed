//! observability README 表格写的告警条数要等于规则文件里的 alert 数，
//! 每条 alert 都要在加载该规则文件的 `*.test.yaml` 里有 `alertname` 用例。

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
const BARE_ENDINGS: &[&str] = &["Drop", "Reject", "Stall", "Errors"];

pub fn check(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut rules = BTreeMap::new();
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
            let alerts = alert_names(&value);
            if !alerts.is_empty() {
                rules.insert(name, alerts);
            }
        }
    }
    let mut failures = compare(&read(root, README)?, &rules, &tests);
    failures.extend(names(&rules));
    Ok(failures)
}

/// 告警名是 `Kxed<域><主语><状态>`；一次性事件用过去分词，所以不以动词原形或复数名词结尾（`docs/NAMING.md` 第 7 节）。
pub fn names(rules: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut failures = Vec::new();
    for (file, alerts) in rules {
        for alert in alerts
            .iter()
            .filter(|alert| !ALERTS.contains(&alert.as_str()))
        {
            let body = alert.strip_prefix(ALERT_PREFIX).unwrap_or_default();
            let shaped = body.starts_with(|character: char| character.is_ascii_uppercase())
                && body
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric());
            if !shaped {
                failures.push(format!("{DIR}/{file}: alert {alert} is not named {ALERT_PREFIX}<Domain><Subject><State>"));
            }
            if let Some(ending) = BARE_ENDINGS.iter().find(|ending| alert.ends_with(**ending)) {
                failures.push(format!("{DIR}/{file}: alert {alert} ends with {ending}; a one-off event ends with a past participle (Dropped, Rejected, Stalled) and a rate with Failing or RatioHigh"));
            }
        }
    }
    failures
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

pub fn alert_names(rules: &Value) -> Vec<String> {
    let groups = rules
        .get("groups")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten();
    groups
        .filter_map(|group| group.get("rules")?.as_sequence())
        .flatten()
        .filter_map(|rule| Some(rule.get("alert")?.as_str()?.to_owned()))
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
