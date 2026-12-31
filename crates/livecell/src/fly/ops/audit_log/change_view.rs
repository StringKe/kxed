//! 详情页的改动对比与原始记录：两者都从同一份脱敏后的载荷派生。

use super::AuditLogPresenter;
use super::change_mask::mask;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// [`audit_change_view`] 的结果。
pub struct AuditChangeView {
    /// 原始记录：原键名、已脱敏、套用过登记的值格式。
    pub changes_pretty: String,
    /// 对比表的行 `{"field", "before", "after"}`；没有 `before` 时只有 `field` 与 `after`。
    pub rows: Value,
    /// 载荷带 `before` 对象时为真，此时 `rows` 只含变了的字段。
    pub compared: bool,
    /// 换过展示名的脱敏载荷，供列表里的变更摘要使用。
    pub labelled: Value,
}

/// 把审计载荷整理成详情页要显示的内容。`changes.redacted` 列出的字段先换成占位文本，再做格式化与比较。
/// `names` 是已解析好的 `(entity, subject_id) -> 展示名`：载荷里 `{entity_type, id}` 对得上时，
/// 对比表的 `id` 行显示名称；登记的值格式优先，原始记录保留编号。
pub fn audit_change_view(
    presenter: Option<&AuditLogPresenter>,
    entity: &str,
    changes: &Value,
    names: &HashMap<(String, String), String>,
) -> AuditChangeView {
    let masked = mask(changes);
    let walk =
        |labels| presenter.map_or_else(|| masked.clone(), |p| p.walk(entity, "", &masked, labels));
    let raw = walk(false);
    let changes_pretty = serde_json::to_string_pretty(&raw).unwrap_or_else(|_| raw.to_string());
    let (rows, compared) = rows(presenter, entity, &masked, names);
    AuditChangeView {
        changes_pretty,
        rows,
        compared,
        labelled: walk(true),
    }
}

/// 一个叶子字段：路径、比较用的脱敏原值、显示值。
type Leaf = (Vec<String>, Value, Value);

/// 对比一侧的脱敏原值与显示值。
type Side = Option<(Value, Value)>;

/// 授权记录的对象标识是 `Type::"id"`，业务记录只有编号，两种键都查。
fn entity_name(
    names: &HashMap<(String, String), String>,
    map: &Map<String, Value>,
) -> Option<String> {
    let kind = map.get("entity_type")?.as_str()?;
    let id = map.get("id")?.as_str()?;
    names
        .get(&(kind.to_owned(), format!("{kind}::\"{id}\"")))
        .or_else(|| names.get(&(kind.to_owned(), id.to_owned())))
        .filter(|name| !name.trim().is_empty())
        .cloned()
}

fn leaves(
    presenter: Option<&AuditLogPresenter>,
    entity: &str,
    names: &HashMap<(String, String), String>,
    prefix: &mut Vec<String>,
    map: &Map<String, Value>,
    out: &mut Vec<Leaf>,
) {
    for (key, value) in map {
        prefix.push(key.clone());
        let path = prefix.join(".");
        let formatted = presenter
            .and_then(|p| p.format_change(entity, &path, key, value))
            .or_else(|| (key == "id").then(|| entity_name(names, map)).flatten());
        match value {
            Value::Object(child) if formatted.is_none() && !child.is_empty() => {
                leaves(presenter, entity, names, prefix, child, out);
            }
            _ => {
                let shown = formatted.map(Value::String).unwrap_or_else(|| {
                    presenter.map_or_else(|| value.clone(), |p| p.walk(entity, &path, value, true))
                });
                out.push((prefix.clone(), value.clone(), shown));
            }
        }
        prefix.pop();
    }
}

fn rows(
    presenter: Option<&AuditLogPresenter>,
    entity: &str,
    masked: &Value,
    names: &HashMap<(String, String), String>,
) -> (Value, bool) {
    let Some(payload) = masked.as_object() else {
        return (json!([]), false);
    };
    let collect = |map: &Map<String, Value>| {
        let mut out = Vec::new();
        leaves(presenter, entity, names, &mut Vec::new(), map, &mut out);
        out
    };
    let after = payload.get("after").and_then(Value::as_object);
    let Some(before) = payload.get("before").and_then(Value::as_object) else {
        let mut content = after.cloned().unwrap_or_else(|| payload.clone());
        if after.is_none() {
            for key in ["before", "after", "redacted", "request_id"] {
                content.remove(key);
            }
        }
        let fields = collect(&content);
        let labels = labels(presenter, entity, fields.iter().map(|leaf| &leaf.0));
        let rows = labels
            .into_iter()
            .zip(fields)
            .map(|(field, (_, _, shown))| json!({"field": field, "after": shown}))
            .collect();
        return (Value::Array(rows), false);
    };

    let mut merged: Vec<(Vec<String>, Side, Side)> = collect(before)
        .into_iter()
        .map(|(path, raw, shown)| (path, Some((raw, shown)), None))
        .collect();
    let mut index: HashMap<Vec<String>, usize> = merged
        .iter()
        .enumerate()
        .map(|(at, row)| (row.0.clone(), at))
        .collect();
    for (path, raw, shown) in after.map(collect).unwrap_or_default() {
        let at = *index.entry(path.clone()).or_insert_with(|| {
            merged.push((path, None, None));
            merged.len() - 1
        });
        merged[at].2 = Some((raw, shown));
    }
    let raw_of = |side: &Side| side.as_ref().map_or(Value::Null, |(raw, _)| raw.clone());
    merged.retain(|(_, old, new)| raw_of(old) != raw_of(new));
    let labels = labels(presenter, entity, merged.iter().map(|row| &row.0));
    let rows = labels
        .into_iter()
        .zip(merged)
        .map(|(field, (_, old, new))| {
            let shown = |side: Side| side.map_or(Value::Null, |(_, shown)| shown);
            json!({"field": field, "before": shown(old), "after": shown(new)})
        })
        .collect();
    (Value::Array(rows), true)
}

/// 每一段路径各自换展示名；登记过名称的完整路径取代它和前面各段。两行换出同一个名称时都退回原路径。
fn labels<'a>(
    presenter: Option<&AuditLogPresenter>,
    entity: &str,
    paths: impl Iterator<Item = &'a Vec<String>>,
) -> Vec<String> {
    let named: Vec<(String, String)> = paths
        .map(|path| {
            let mut parts: Vec<&str> = Vec::new();
            for at in 0..path.len() {
                let full = path[..=at].join(".");
                let whole = presenter
                    .filter(|_| at > 0)
                    .and_then(|p| p.path_label(entity, &full));
                if let Some(label) = whole {
                    parts.clear();
                    parts.push(label);
                } else {
                    let label = presenter.and_then(|p| p.key_label(entity, &full, &path[at]));
                    parts.push(label.map_or(path[at].as_str(), String::as_str));
                }
            }
            (parts.join("."), path.join("."))
        })
        .collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (label, _) in &named {
        *seen.entry(label).or_default() += 1;
    }
    named
        .iter()
        .map(|(label, raw)| {
            if seen[label.as_str()] > 1 {
                raw.clone()
            } else {
                label.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(presenter: Option<&AuditLogPresenter>, changes: Value) -> AuditChangeView {
        audit_change_view(presenter, "sites", &changes, &HashMap::new())
    }

    #[test]
    fn entity_references_show_the_resolved_name_but_the_raw_record_keeps_the_id() {
        let names = HashMap::from([(
            ("Employee".to_owned(), "Employee::\"7\"".to_owned()),
            "Ann".to_owned(),
        )]);
        let changes = json!({
            "child": {"entity_type": "Employee", "id": "7"},
            "parent": {"entity_type": "Role", "id": "7"}
        });
        let shown = audit_change_view(None, "Employee", &changes, &names);
        let row = |field: &str| {
            shown
                .rows
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["field"] == field)
                .map(|row| row["after"].clone())
        };
        assert_eq!(row("child.id"), Some(json!("Ann")));
        assert_eq!(row("parent.id"), Some(json!("7")));
        assert!(!shown.changes_pretty.contains("Ann"));
    }

    #[test]
    fn compares_nested_paths_and_lists_only_changed_fields() {
        let presenter = AuditLogPresenter::new()
            .change_key_labels([("banner", "横幅"), ("color", "颜色")])
            .change_key_label_for("sites", "banner.link_url", "链接")
            .change_value_format_with(|entity, field, value| {
                (entity == "sites" && field == "limit").then(|| format!("{value} 个"))
            });
        let shown = view(
            Some(&presenter),
            json!({
                "before": {"banner": {"link_url": "/a", "title": "t"}, "tags": [1], "limit": 6,
                    "color": "#000000", "gone": null},
                "after": {"banner": {"link_url": "/b", "title": "t"}, "tags": [1, 2], "limit": 8,
                    "color": "#000000"},
                "request_id": "r1"
            }),
        );
        assert!(shown.compared);
        let mut rows = shown.rows.as_array().unwrap().clone();
        rows.sort_by_key(|row| row["field"].to_string());
        let mut expected = vec![
            json!({"field": "链接", "before": "/a", "after": "/b"}),
            json!({"field": "tags", "before": [1], "after": [1, 2]}),
            json!({"field": "limit", "before": "6 个", "after": "8 个"}),
        ];
        expected.sort_by_key(|row| row["field"].to_string());
        assert_eq!(rows, expected);
    }

    #[test]
    fn redacted_values_never_reach_the_table_or_the_raw_record() {
        let shown = view(
            None,
            json!({
                "before": {"password": "old-secret", "auth": {"token": "old-token"}, "name": "a"},
                "after": {"password": "new-secret", "auth": {"token": "new-token"}, "name": "b"},
                "password": "top-secret",
                "redacted": ["password", "auth.token"]
            }),
        );
        let all = format!("{}{}{}", shown.changes_pretty, shown.rows, shown.labelled);
        for secret in [
            "old-secret",
            "new-secret",
            "top-secret",
            "old-token",
            "new-token",
        ] {
            assert!(!all.contains(secret), "{all}");
        }
        assert_eq!(
            shown.rows,
            json!([{"field": "name", "before": "a", "after": "b"}])
        );
    }

    #[test]
    fn payload_without_before_lists_fields_only() {
        let shown = view(None, json!({"role": "admin", "request_id": "r1"}));
        assert!(!shown.compared);
        assert_eq!(shown.rows, json!([{"field": "role", "after": "admin"}]));
    }

    #[test]
    fn a_full_path_label_replaces_its_prefix_and_keeps_the_unregistered_tail() {
        let presenter = AuditLogPresenter::new()
            .change_key_labels([("banner", "横幅"), ("banner.popup", "弹窗")]);
        let shown = view(Some(&presenter), json!({"banner": {"popup": {"delay": 3}}}));
        assert_eq!(shown.rows, json!([{"field": "弹窗.delay", "after": 3}]));
    }

    #[test]
    fn masking_formatter_still_reports_a_change() {
        let presenter =
            AuditLogPresenter::new().change_value_format("phone", |_| Some("***".to_owned()));
        let shown = view(
            Some(&presenter),
            json!({"before": {"phone": "111"}, "after": {"phone": "222"}}),
        );
        assert_eq!(
            shown.rows,
            json!([{"field": "phone", "before": "***", "after": "***"}])
        );
        assert!(
            !shown.changes_pretty.contains("111"),
            "{}",
            shown.changes_pretty
        );
    }
}
