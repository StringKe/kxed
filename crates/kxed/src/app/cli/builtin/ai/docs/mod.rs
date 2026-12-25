//! `ai docs show`：按任务场景或 Rust 类型/方法检索同版 kxed/Fly 文档、正反例与验收入口，标明版本来源。

mod catalog;

use super::super::about;
use crate::server::metrics::build_info::{KXED_VERSION, kxed_revision};
use catalog::{DocEntry, ENTRIES};
use kxed_core::AppErr;
use kxed_core::command::{JSON_OPTION, Output, ParsedArgs, Record, Table, usage_error};
use serde_json::{Value, json};

pub(super) fn show(args: &ParsedArgs) -> Result<Output, AppErr> {
    let topic: Option<String> = args
        .value("topic")
        .map_err(|error| usage_error(error.to_string()))?;
    let query: Option<String> = args
        .value("query")
        .map_err(|error| usage_error(error.to_string()))?;

    let matches = filter_entries(topic.as_deref(), query.as_deref())?;
    let version = version_source();
    let enabled = enabled_livecell_features();

    if args.has_flag(JSON_OPTION) {
        let items: Vec<Value> = matches
            .iter()
            .map(|entry| {
                json!({
                    "topic": entry.topic,
                    "title": entry.title,
                    "required_features": entry.required_features,
                    "types": entry.types,
                    "docs": entry.docs,
                    "summary": entry.summary,
                    "correct_pattern": entry.correct_pattern,
                    "anti_pattern": entry.anti_pattern,
                    "verify": entry.verify,
                })
            })
            .collect();
        return Ok(Output::Value(json!({
            "version": version,
            "enabled_livecell_features": enabled,
            "query": query,
            "topic": topic,
            "items": items,
        })));
    }

    if topic.is_none() && query.is_none() {
        return Ok(render_index(&version, &enabled));
    }

    if matches.is_empty() {
        let mut record = Record::new()
            .field("kxed_version", KXED_VERSION)
            .field("kxed_revision", kxed_revision())
            .field("version_status", version_status_text())
            .field("matches", 0)
            .note("未命中匹配条目；可去掉 --query 列出全部主题，或核对当前工作区源码与 crates/livecell/docs/。");
        let topics: Vec<&str> = ENTRIES.iter().map(|entry| entry.topic).collect();
        record = record.field("available_topics", topics.as_slice());
        return Ok(record.into());
    }

    let mut out = String::new();
    out.push_str(&format!(
        "kxed {} ({}) · {}\n",
        KXED_VERSION,
        kxed_revision(),
        version_status_text()
    ));
    out.push_str(&format!(
        "已启用 Livecell/Fly 特性: {}\n\n",
        if enabled.is_empty() {
            "无（当前二进制未启用 livecell 特性）".to_owned()
        } else {
            enabled.join(", ")
        }
    ));
    for entry in matches {
        out.push_str(&format!("## {} [{}]\n", entry.title, entry.topic));
        out.push_str(&format!(
            "- 所需特性: {}\n",
            entry.required_features.join(", ")
        ));
        out.push_str(&format!("- 同版文档: {}\n", entry.docs.join(" · ")));
        out.push_str(&format!("- 关键类型: {}\n", entry.types.join(", ")));
        out.push_str(&format!("- 规则摘要: {}\n", entry.summary));
        out.push_str(&format!("- 正确写法: {}\n", entry.correct_pattern));
        out.push_str(&format!("- 常见反例: {}\n", entry.anti_pattern));
        out.push_str(&format!("- 验收检查: {}\n\n", entry.verify));
    }
    Ok(Output::text(out.trim_end()))
}

fn filter_entries(
    topic: Option<&str>,
    query: Option<&str>,
) -> Result<Vec<&'static DocEntry>, AppErr> {
    if let Some(target) = topic {
        let found: Vec<_> = ENTRIES
            .iter()
            .filter(|entry| entry.topic.eq_ignore_ascii_case(target))
            .collect();
        if found.is_empty() {
            let valid: Vec<&str> = ENTRIES.iter().map(|entry| entry.topic).collect();
            return Err(usage_error(format!(
                "unknown --topic {target:?}; valid topics: {}",
                valid.join(", ")
            )));
        }
        return Ok(found);
    }
    let Some(raw) = query.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(ENTRIES.iter().collect());
    };
    let needle = raw.to_lowercase();
    let tokens: Vec<&str> = needle.split_whitespace().collect();
    Ok(ENTRIES
        .iter()
        .filter(|entry| {
            tokens.iter().all(|token| {
                entry.topic.to_lowercase().contains(token)
                    || entry.title.to_lowercase().contains(token)
                    || entry.summary.to_lowercase().contains(token)
                    || entry.correct_pattern.to_lowercase().contains(token)
                    || entry.anti_pattern.to_lowercase().contains(token)
                    || entry
                        .keywords
                        .iter()
                        .any(|kw| kw.to_lowercase().contains(token))
                    || entry
                        .types
                        .iter()
                        .any(|ty| ty.to_lowercase().contains(token))
            })
        })
        .collect())
}

fn render_index(version: &Value, enabled: &[String]) -> Output {
    let mut table = Table::new(["topic", "title", "features", "docs"]);
    for entry in ENTRIES {
        table.push((
            entry.topic,
            entry.title,
            entry.required_features.join(", "),
            entry.docs.join(", "),
        ));
    }
    let rev = version["kxed_revision"].as_str().unwrap_or("unknown");
    let status = version["status"].as_str().unwrap_or("unknown");
    let feat_note = if enabled.is_empty() {
        "none".to_owned()
    } else {
        enabled.join(", ")
    };
    Output::from(table)
        .with_note(format!("source: kxed {KXED_VERSION} ({rev}) · {status}"))
        .with_note(format!("enabled livecell features: {feat_note}"))
        .with_note(
            "tip: pass --topic <slug> or --query <task-or-type> for exact patterns and anti-patterns",
        )
}

pub(super) fn version_source() -> Value {
    let rev = kxed_revision();
    json!({
        "kxed_version": KXED_VERSION,
        "kxed_revision": rev,
        "exact_match": !is_uncertain_revision(rev),
        "status": version_status_text(),
        "docs_root": "crates/livecell/docs/",
        "skill_path": ".claude/skills/kxed-fly-development/SKILL.md",
    })
}

pub(super) fn is_uncertain_revision(rev: &str) -> bool {
    rev.is_empty() || rev == "unknown" || rev.ends_with("-dirty")
}

pub(super) fn version_status_text() -> &'static str {
    let rev = kxed_revision();
    if rev == "unknown" || rev.is_empty() {
        "未知修订号：请核对 Cargo.lock 与本地依赖检出源码，勿静默对照远端主分支"
    } else if rev.ends_with("-dirty") {
        "本地工作区有未提交改动：请以当前工作区源码与测试为准，勿静默对照远端主分支"
    } else {
        "已锁定同版修订号：文档路径与示例对应当前二进制编译提交"
    }
}

pub(super) fn enabled_livecell_features() -> Vec<String> {
    about::compiled_features()
        .into_iter()
        .filter(|name| name.starts_with("livecell"))
        .collect()
}
