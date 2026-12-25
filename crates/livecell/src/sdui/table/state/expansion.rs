//! 树形节点与展开行的展开状态。状态由服务端持有：浏览器只发意图 `{"$toggle": key}` 或 `{"$all": true}`，TableState 在应用时解析成 key 数组并经 `handle` 写回 field store，重挂回放的是解析后的数组而不是意图。
//! 懒加载子行与展开行数据只在 mount 与 event 里取回，render 只读结果。

use super::TableState;
use crate::sdui::table::records::{Record, tree};
use fnv::FnvHashSet;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 树形节点展开集合的 field 键。
pub const KEY_EXPANDED: &str = "expanded";

/// 展开行（`Table::expandable`）集合的 field 键。
pub const KEY_DETAILS: &str = "details";

/// 切换一个 key 的意图：`{"$toggle": "<key>"}`。
pub const SET_TOGGLE: &str = "$toggle";

/// 全部展开或全部选中的意图：`{"$all": true}`，在应用时取当时已经取回的全部 key。
pub const SET_ALL: &str = "$all";

#[derive(Clone, Default)]
pub(super) struct Expansion {
    tree: BTreeSet<String>,
    tree_fast: FnvHashSet<String>,
    rows: BTreeSet<String>,
    details: BTreeMap<String, Value>,
}

impl Expansion {
    pub(super) fn is_details_empty(&self) -> bool {
        self.details.is_empty()
    }

    pub(super) fn forget_details(&mut self) {
        self.details.clear();
    }
}

impl TableState {
    pub fn expanded_path(&self) -> String {
        self.field_path(KEY_EXPANDED)
    }

    pub fn expanded_target(&self) -> String {
        self.field_target(KEY_EXPANDED)
    }

    pub fn details_path(&self) -> String {
        self.field_path(KEY_DETAILS)
    }

    pub fn details_target(&self) -> String {
        self.field_target(KEY_DETAILS)
    }

    /// 是否按树形渲染：查询声明了父字段，或数据源返回了带子行的记录。
    pub fn is_tree(&self) -> bool {
        self.query.tree_parent().is_some() || self.records().iter().any(Record::has_children)
    }

    /// 树节点是否展开。只有已经取回子行的节点才算展开，懒加载失败的节点仍显示为收起。
    pub fn is_expanded(&self, key: &str) -> bool {
        self.expansion.tree.contains(key)
            && self
                .find_record(key)
                .is_some_and(|record| record.children().is_some())
    }

    /// 已有 `Record` 引用时的 $O(1)$ 展开判断，避免重复做整树查找与 BTree 指针跳转。
    pub(crate) fn is_record_expanded(&self, record: &Record) -> bool {
        record.children().is_some()
            && !self.expansion.tree_fast.is_empty()
            && self.expansion.tree_fast.contains(record.key())
    }

    pub fn is_detail_open(&self, key: &str) -> bool {
        !self.expansion.rows.is_empty() && self.expansion.rows.contains(key)
    }

    /// 展开行预取的数据，`RecordSource::detail` 的结果。
    pub fn detail(&self, key: &str) -> Option<&Value> {
        self.expansion.details.get(key)
    }

    /// 全部已经取回的节点，深度优先。非树形表格就是当前这一页。
    pub fn loaded_records(&self) -> Vec<&Record> {
        let mut records = Vec::new();
        tree::walk(self.records(), 0, &mut |record, _| records.push(record));
        records
    }

    pub fn find_record(&self, key: &str) -> Option<&Record> {
        tree::find(self.records(), key)
    }

    pub(crate) fn loaded_keys(&self) -> Vec<String> {
        self.loaded_records()
            .into_iter()
            .map(|record| record.key().to_string())
            .collect()
    }

    /// 只接受已经取回、且确实有子行的节点；解析结果排进待写回队列。
    pub(super) fn apply_expanded(&mut self, value: &Value) {
        let expandable: Vec<String> = self
            .loaded_records()
            .into_iter()
            .filter(|record| record.has_children())
            .map(|record| record.key().to_string())
            .collect();
        let (next, intent) = resolve(&self.expansion.tree, value, &expandable);
        if intent {
            self.write_back(self.expanded_path(), next.iter().cloned());
        }
        let exp = Arc::make_mut(&mut self.expansion);
        exp.tree_fast = next.iter().cloned().collect();
        exp.tree = next;
    }

    pub(super) fn apply_details(&mut self, value: &Value) {
        let keys = self.loaded_keys();
        let (next, intent) = resolve(&self.expansion.rows, value, &keys);
        if intent {
            self.write_back(self.details_path(), next.iter().cloned());
        }
        Arc::make_mut(&mut self.expansion).rows = next;
    }

    /// 取回展开节点的懒加载子行，再取展开行的数据。子行本身也可能在展开集合里（重挂回放），因此逐层循环到没有新节点可取。失败按 `load` 的规则处理：永久失败清掉快照。
    pub(crate) async fn load_expansion(&mut self) {
        let query = self.source_query();
        loop {
            let pending: Vec<String> = self
                .expansion
                .tree
                .iter()
                .filter(|key| self.find_record(key).is_some_and(Record::awaits_children))
                .cloned()
                .collect();
            if pending.is_empty() {
                break;
            }
            for key in pending {
                let source = self.source.clone();
                match source.children(&query, &key).await {
                    Ok(page) => self.attach_children(&key, page.records().to_vec()),
                    Err(error) => return self.fail(error),
                }
            }
        }
        let missing: Vec<String> = self
            .expansion
            .rows
            .iter()
            .filter(|key| !self.expansion.details.contains_key(*key))
            .filter(|key| self.find_record(key).is_some())
            .cloned()
            .collect();
        for key in missing {
            let source = self.source.clone();
            match source.detail(&query, &key).await {
                Ok(value) => {
                    Arc::make_mut(&mut self.expansion)
                        .details
                        .insert(key, value);
                }
                Err(error) => return self.fail(error),
            }
        }
    }

    /// 联动勾选下，已勾中的父行在子行取回之后把子行一并带上，勾选状态因此与「父行已选」一致。
    fn attach_children(&mut self, key: &str, children: Vec<Record>) {
        let Some(record) = tree::find_mut(self.snapshot.records_mut(), key) else {
            return;
        };
        record.attach_children(children);
        self.extend_selection(key);
    }
}

/// 一份展开集合最多记住的 key 数。数组来自重挂回放，嵌套节点在父节点取回之前还找不到，因此数组不按已取回的节点过滤，只限条数；取数与渲染只认真正取回的节点。
const MAX_EXPANDED: usize = 1_000;

/// 意图收敛到 `allowed` 之内并需要写回；数组原样收下（限条数），不需要写回。
fn resolve(
    current: &BTreeSet<String>,
    value: &Value,
    allowed: &[String],
) -> (BTreeSet<String>, bool) {
    match value {
        Value::Object(intent) if intent.get(SET_ALL) == Some(&Value::Bool(true)) => {
            (allowed.iter().cloned().collect(), true)
        }
        Value::Object(intent) => {
            let mut next = current.clone();
            if let Some(key) = intent.get(SET_TOGGLE).and_then(key_text)
                && !next.remove(&key)
                && allowed.contains(&key)
                && next.len() < MAX_EXPANDED
            {
                next.insert(key);
            }
            (next, true)
        }
        Value::Array(items) => (
            items
                .iter()
                .filter_map(key_text)
                .take(MAX_EXPANDED)
                .collect(),
            false,
        ),
        _ => (BTreeSet::new(), false),
    }
}

pub(super) fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
