//! 表格控件的 wire 契约：行内编辑路径、行选择读取，以及把当前查询写回浏览器地址。

use super::column::{escape_segment, unescape_segment, EDIT_SEGMENT};
use super::state::{TableState, KEY_SELECTED, TABLE_FIELD_ROOT};
use crate::schema::ClosureCtx;
use crate::{ComponentEvent, ComponentOperation, EventContext};
use serde_json::Value;

/// 一次行内编辑：哪一列、哪一行、改成了什么。
#[derive(Clone, Debug, PartialEq)]
pub struct TableEdit {
    pub column: String,
    pub key: String,
    pub value: Value,
}

impl TableState {
    /// 本表在 field store 里的命名空间，例如 `$table.users`。
    pub fn field_root(&self) -> String {
        format!("{}.{}", TABLE_FIELD_ROOT, self.table())
    }

    /// 一个单元格的编辑路径，例如 `$table.users.$edit.status:42`。列名与行 key 都先
    /// 转义：`.` 会多切一段，纯数字段会被 store 当成数组下标而按下标扩容。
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

    /// 从事件里解出这次行内编辑。目标不属于本表或不是编辑路径时返回 None，
    /// 组件据此把事件继续交给其他控件。
    pub fn edit(&self, event: &ComponentEvent) -> Option<TableEdit> {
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

    /// 行选择在 field store 里的路径。
    pub fn selected_path(&self) -> String {
        self.field_path(KEY_SELECTED)
    }

    pub fn selected_target(&self) -> String {
        self.field_target(KEY_SELECTED)
    }

    /// 渲染期读回的选中集合。选中项是当前页 key 的数组，只活在 field store 里，
    /// 既不进 URL 也不改变查询，`MAX_PER_PAGE` 因此就是一次能选中的上限。
    pub fn selected(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        selected_keys(ctx, &self.selected_path())
    }

    /// 把当前查询写回浏览器地址。产品在 `TableEvent::Reload` 之后调用它，排序、页码
    /// 与筛选因此进入 URL，浏览器回退与换进程重挂都能重建出同一页。
    pub fn sync_url(&self, context: &mut EventContext<'_>) {
        context.navigate(self.url_for(self.query()));
    }
}

/// 从渲染上下文按路径读回选中集合。单值按一个元素处理，其余形状按空集合处理。
pub fn selected_keys(ctx: &ClosureCtx<'_>, path: &str) -> Vec<String> {
    match ctx.get(path) {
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
