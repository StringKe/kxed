//! 表格控件的 wire 契约：行内编辑路径、行选择读取、拖拽重排，以及把当前查询写回浏览器地址。

use super::column::{EDIT_SEGMENT, escape_segment, unescape_segment};
use super::query::MAX_PER_PAGE;
use super::records::Record;
use super::state::{KEY_SELECTED, REORDER_SEGMENT, TABLE_FIELD_ROOT, TableState};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx};
use fnv::FnvHashSet;
use serde_json::Value;

const RELOAD_SEGMENT: &str = "$reload";

/// 一次行内编辑：哪一列、哪一行、改成了什么。
#[derive(Clone, Debug, PartialEq)]
pub struct TableEdit {
    pub column: String,
    pub key: String,
    pub value: Value,
}

/// 一次行重排：把本页第 `from` 行挪到第 `to` 行，两者都是应用时这一页里的位置。`keys` 是挪动之后本页 key 的完整顺序，handler 直接按它写回持久化顺序即可。
#[derive(Clone, Debug, PartialEq)]
pub struct TableReorder {
    from: usize,
    to: usize,
    key: String,
    keys: Vec<String>,
}

impl TableReorder {
    pub const fn from(&self) -> usize {
        self.from
    }

    pub const fn to(&self) -> usize {
        self.to
    }

    /// 被拖动那一行的 key。
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }
}

impl TableState {
    /// 本表在 field store 里的命名空间，例如 `$table.users`；纯数字表名写成 `$table._7`。
    pub fn field_root(&self) -> String {
        format!("{}.{}", TABLE_FIELD_ROOT, self.field_segment())
    }

    /// 一个单元格的编辑路径，例如 `$table.users.$edit.status:42`。列名与行 key 都先转义：`.` 会多切一段，纯数字段会被 store 当成数组下标而按下标扩容。
    pub fn edit_path(&self, column: &str, key: &str) -> String {
        format!(
            "{}.{}.{}:{}",
            self.field_root(),
            EDIT_SEGMENT,
            escape_segment(column),
            escape_segment(key)
        )
    }

    pub fn edit_target(&self, column: &str, key: &str) -> String {
        format!("field:{}", self.edit_path(column, key))
    }

    /// 只做路径解析，不做授权：列、行与取值的复核在 `Table::edit`。
    pub(crate) fn parse_edit(&self, event: &ComponentEvent) -> Option<TableEdit> {
        let ComponentOperation::Update { value } = &event.operation else {
            return None;
        };
        let rest = event
            .target
            .strip_prefix("field:")?
            .strip_prefix(self.field_root().as_str())?
            .strip_prefix('.')?
            .strip_prefix(EDIT_SEGMENT)?
            .strip_prefix('.')?;
        let (column, key) = rest.split_once(':')?;
        Some(TableEdit {
            column: unescape_segment(column),
            key: unescape_segment(key),
            value: value.clone(),
        })
    }

    /// 重排动作的 wire 目标。它不是 `$field.*`，runtime 因此把事件原样交给组件。
    pub fn reorder_action(&self) -> String {
        format!("{}.{}", self.field_root(), REORDER_SEGMENT)
    }

    /// 按当前查询重新取数的 wire 目标，读取失败行的重试按钮发它。查询没变，所以不能走 `TableQuery::has_same_data` 比较，`apply_event` 见到它直接返回 `Reload`。
    pub fn reload_action(&self) -> String {
        format!("{}.{}", self.field_root(), RELOAD_SEGMENT)
    }

    /// 从事件 `[from, to, key?]` 里解出这次行重排，按应用时的这一页解析：带 key 时被拖的行按 key 找，落点按渲染时的位移 `to - from` 相对它平移，同一次渲染上的第二次拖动因此不会挪到别的行。
    /// 找不到 key、落点越界、两端相同或不是本表的重排目标都返回 None。
    pub fn reorder(&self, event: &ComponentEvent) -> Option<TableReorder> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        if event.target != self.reorder_action() {
            return None;
        }
        let mut keys: Vec<String> = self
            .records()
            .iter()
            .map(|record| record.key().to_string())
            .collect();
        let shown = index_param(params.first())?;
        let target = index_param(params.get(1))?;
        let from = match params.get(2).and_then(Value::as_str) {
            Some(dragged) if keys.get(shown).is_some_and(|key| key == dragged) => shown,
            Some(dragged) => keys.iter().position(|key| key == dragged)?,
            None => shown,
        };
        let to = usize::try_from(from as i64 + target as i64 - shown as i64).ok()?;
        if from >= keys.len() || to >= keys.len() || from == to {
            return None;
        }
        let key = keys.remove(from);
        keys.insert(to, key.clone());
        Some(TableReorder {
            from,
            to,
            key,
            keys,
        })
    }

    /// 行选择在 field store 里的路径。
    pub fn selected_path(&self) -> String {
        self.field_path(KEY_SELECTED)
    }

    pub fn selected_target(&self) -> String {
        self.field_target(KEY_SELECTED)
    }

    /// 渲染期读回的选中集合，规则见 `current_selection`。
    pub fn selected(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        self.current_selection(ctx.get(&self.selected_path()))
    }

    /// 事件处理时的选中集合，`field_store` 取自 `EventCtx::field_store`。批量动作按它执行，而不是按渲染时写进按钮参数的那一组 key：同一次渲染上先改勾选再点批量动作，动作落在改过的集合上。
    pub fn selection(&self, field_store: &Value) -> Vec<String> {
        self.current_selection(crate::sdui::store::get_path(
            field_store,
            &self.selected_path(),
        ))
    }

    /// store 里的数组由浏览器勾选或 `handle` 写回意图解析出的 key，本进程里的解析结果优先。
    /// 只保留当前页已取回记录（树形表格含已取回的子行）的 key，去重后最多 `MAX_PER_PAGE` 条，批量动作因此碰不到别页或别的租户的记录。
    /// 选中集合作废之后一律按空集合处理，store 里的既有 key 在下一次勾选时被整份覆盖。
    fn current_selection(&self, stored: Option<&Value>) -> Vec<String> {
        if self.is_selection_stale() {
            return Vec::new();
        }
        let keys = match self.selected_page() {
            Some([]) => return Vec::new(),
            Some(keys) => keys.to_vec(),
            None => {
                let keys = stored_keys(stored);
                if keys.is_empty() {
                    return Vec::new();
                }
                keys
            }
        };
        let mut wanted: FnvHashSet<&str> = FnvHashSet::with_capacity_and_hasher(
            keys.len().min(MAX_PER_PAGE as usize),
            Default::default(),
        );
        for key in &keys {
            wanted.insert(key.as_str());
        }
        let mut present: FnvHashSet<&str> =
            FnvHashSet::with_capacity_and_hasher(wanted.len(), Default::default());
        collect_present_keys(self.records(), &wanted, &mut present);
        if present.is_empty() {
            return Vec::new();
        }
        let mut result = Vec::with_capacity(present.len().min(MAX_PER_PAGE as usize));
        for key in keys {
            if present.remove(key.as_str()) {
                result.push(key);
                if present.is_empty() || result.len() >= MAX_PER_PAGE as usize {
                    break;
                }
            }
        }
        result
    }

    /// 把当前查询写回浏览器地址。产品在事件被本表接下之后调用它，排序、页码、筛选与列可见性因此进入 URL，浏览器回退与换进程重挂都能重建出同一页。
    /// 若当前处于筛选快照缺失的 fail-closed 状态，不覆盖地址栏，避免静默剥离过期的 `<表>_fref`。
    pub fn sync_url(&self, ctx: &mut EventCtx<'_>) {
        if self.has_missing_filter_ref() {
            return;
        }
        ctx.push_url(self.url_for(self.query()));
    }

    /// 原地同步浏览器地址栏并刷新本表记录的 `location_query`，避免后续 `matches_location()` 误判。
    #[cfg(feature = "fly")]
    pub(crate) fn sync_url_in_place(&mut self, ctx: &mut EventCtx<'_>) {
        if self.has_missing_filter_ref() {
            return;
        }
        let url = self.url_for(self.query());
        let query = url.split_once('?').map_or("", |(_, q)| q).to_owned();
        self.set_location_query(query);
        ctx.push_url(url);
    }
}

/// 从渲染上下文按路径读回选中集合。单值按一个元素处理，其余形状按空集合处理。
pub fn selected_keys(ctx: &ClosureCtx<'_>, path: &str) -> Vec<String> {
    stored_keys(ctx.get(path))
}

fn collect_present_keys<'a>(
    records: &'a [Record],
    wanted: &FnvHashSet<&str>,
    present: &mut FnvHashSet<&'a str>,
) {
    for record in records {
        let key = record.key();
        if wanted.contains(key) {
            present.insert(key);
            if present.len() == wanted.len() {
                return;
            }
        }
        if let Some(children) = record.children() {
            collect_present_keys(children, wanted, present);
            if present.len() == wanted.len() {
                return;
            }
        }
    }
}

fn stored_keys(stored: Option<&Value>) -> Vec<String> {
    match stored {
        Some(Value::Array(items)) => items.iter().filter_map(key_text).collect(),
        Some(value) => key_text(value).into_iter().collect(),
        None => Vec::new(),
    }
}

fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn index_param(value: Option<&Value>) -> Option<usize> {
    match value? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .and_then(|index| usize::try_from(index).ok())
}
