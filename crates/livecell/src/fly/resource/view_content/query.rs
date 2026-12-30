use super::{VIEW_TAB_QUERY_KEY, ViewBlock, ViewContent};
use crate::fly::resource::{RELATION_QUERY_KEY, parse_relation_query};
use crate::sdui::{modal_open_field, modal_scope};

/// 从 URL query 解析 `tab` 参数值。
pub fn parse_view_tab_query(query: Option<&str>) -> Option<String> {
    let raw = query?.trim_start_matches('?');
    (!raw.is_empty()).then(|| {
        form_urlencoded::parse(raw.as_bytes())
            .find(|(key, _)| key == VIEW_TAB_QUERY_KEY)
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.is_empty())
    })?
}

/// 在保留各子表分页/筛选查询参数的前提下写入或更新 `tab=<slug>`，同时清理旧 `relation=` 参数。
pub fn with_view_tab_query(path: &str, query: Option<&str>, slug: &str) -> (String, String) {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in query
        .into_iter()
        .flat_map(|q| form_urlencoded::parse(q.trim_start_matches('?').as_bytes()))
    {
        if k != VIEW_TAB_QUERY_KEY && k != RELATION_QUERY_KEY {
            ser.append_pair(&k, &v);
        }
    }
    ser.append_pair(VIEW_TAB_QUERY_KEY, slug);
    let encoded = ser.finish();
    (format!("{path}?{encoded}"), encoded)
}

pub(super) fn resolve_active_tab(content: &ViewContent, query: Option<&str>) -> usize {
    if let Some(req) = parse_view_tab_query(query)
        && let Some(index) = content.tabs().iter().position(|tab| tab.slug() == req)
    {
        return index;
    }
    if let Some(rel_req) = parse_relation_query(query)
        && let Some(index) = content.tabs().iter().position(|tab| {
            tab.blocks()
                .iter()
                .any(|block| matches!(block, ViewBlock::Relation(slug) if slug == &rel_req))
        })
    {
        return index;
    }
    0
}

pub(super) fn target_matches_relation(target: &str, slug: &str) -> bool {
    let seg = if slug.parse::<usize>().is_ok() {
        format!("_{slug}")
    } else {
        slug.to_owned()
    };
    target == format!("fly_delete:{slug}")
        || target == format!("fly_dismiss_feedback:{slug}")
        || target.starts_with(&format!("fly_action:{slug}:"))
        || target.starts_with(&format!("field:$table.{seg}."))
        || target.starts_with(&format!("$table.{seg}."))
        || {
            // 子表动作弹窗的开合与字段写入，弹窗 key 以子表的动作命名空间开头。
            let key = format!("fly-action:{slug}:");
            target.starts_with(&format!("field:{}", modal_open_field(&key)))
                || target.starts_with(&format!("field:{}", modal_scope(&key)))
        }
}
