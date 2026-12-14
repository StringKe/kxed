//! 高级筛选条件数组与逻辑组合模式的 URL 编解码：`<表>_fc` 编码紧凑 JSON 数组，`<表>_fm=any` 仅在允许 OR 且非默认时写出。

use super::codec::pair;
use super::TableUrl;
use crate::sdui::table::query::{FilterCondition, FilterMatch, TableQuery};
use std::collections::BTreeMap;

/// URL 查询参数中高级筛选条件数组键（`<表>_fc`）。
pub const KEY_FILTER_RULES: &str = "fc";

/// URL 查询参数中高级筛选组合模式键（`<表>_fm`）。
pub const KEY_FILTER_MATCH: &str = "fm";

impl TableUrl {
    /// 解码 `<表>_fc` 与 `<表>_fm`，严格按能力白名单过滤字段、操作符、OR 与条件条数上限。
    pub(super) fn decode_filter_rules(
        &self,
        pairs: &BTreeMap<String, String>,
        result: &mut TableQuery,
    ) {
        if let Some(raw) = pairs.get(&self.key(KEY_FILTER_RULES)) {
            if raw.trim().is_empty() {
                result.set_conditions(Vec::new());
            } else if let Ok(parsed) = serde_json::from_str::<Vec<FilterCondition>>(raw) {
                let conditions: Vec<FilterCondition> = parsed
                    .into_iter()
                    .filter(|condition| {
                        self.capabilities
                            .allows_advanced_filter(&condition.field, condition.op)
                            && condition.is_effective()
                    })
                    .take(self.capabilities.max_filter_conditions())
                    .collect();
                result.set_conditions(conditions);
            }
        }
        if let Some(raw) = pairs.get(&self.key(KEY_FILTER_MATCH)) {
            if self.capabilities.allows_filter_or() {
                if raw.trim().is_empty() {
                    result.set_filter_match(FilterMatch::All);
                } else if let Some(filter_match) = FilterMatch::parse(raw) {
                    result.set_filter_match(filter_match);
                }
            }
        }
    }

    pub(super) fn filter_rule_pairs(
        &self,
        query: &TableQuery,
        defaults: &TableQuery,
    ) -> Vec<String> {
        let mut pairs = Vec::new();
        if query.conditions() != defaults.conditions() {
            if query.conditions().is_empty() {
                pairs.push(pair(&self.key(KEY_FILTER_RULES), ""));
            } else if let Ok(encoded) = serde_json::to_string(query.conditions()) {
                pairs.push(pair(&self.key(KEY_FILTER_RULES), &encoded));
            }
        }
        if self.capabilities.allows_filter_or() && query.filter_match() != defaults.filter_match() {
            pairs.push(pair(
                &self.key(KEY_FILTER_MATCH),
                query.filter_match().as_str(),
            ));
        }
        pairs
    }
}
