//! 分页的 wire 事件：页码按钮是结构化调用 `$pagination.<名>.$page`，参数 `[页码]`；每页条数下拉与
//! 直接写页码是 `field:$pagination.<名>.per_page|page` 更新。名字不完全相同一律 Ignored。

use super::{PaginationState, KEY_PAGE, KEY_PER_PAGE, PAGINATION_FIELD_ROOT};
use crate::{ComponentEvent, ComponentOperation, EventContext};
use serde_json::Value;

/// 一条事件对这个分页组件的意义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaginationEvent {
    /// 目标不属于本组件，调用方必须原样放行给其他组件。
    Ignored,
    /// 属于本组件但页码与条数都没变：参数无效、已在该页、条数不在可选项里或组件被禁用。
    Unchanged,
    /// 页码或每页条数变了，调用方按新状态重新取数。
    Changed,
}

impl PaginationEvent {
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Unchanged | Self::Changed)
    }

    pub const fn is_changed(self) -> bool {
        matches!(self, Self::Changed)
    }
}

enum Request {
    Page(Option<u32>),
    PerPage(Option<u32>),
}

impl PaginationState {
    /// 应用一条事件，只改本状态，不取数也不写 store。页码按应用时的总页数钳制，
    /// 渲染之后总数变小时，旧按钮上的页码不会越界。
    pub fn apply(&mut self, event: &ComponentEvent) -> PaginationEvent {
        let Some(request) = self.parse(event) else {
            return PaginationEvent::Ignored;
        };
        if self.disabled {
            return PaginationEvent::Unchanged;
        }
        let changed = match request {
            Request::Page(Some(page)) => self.set_page(page),
            Request::PerPage(Some(per_page)) => self.set_per_page(per_page),
            Request::Page(None) | Request::PerPage(None) => false,
        };
        if changed {
            PaginationEvent::Changed
        } else {
            PaginationEvent::Unchanged
        }
    }

    /// 组件 `event` 的入口：应用事件，把钳制后的页码与条数写回 store；打开 URL 同步时
    /// 页码或条数一变就导航到新地址，数据在新地址的 mount 里按 `read_location` 取。
    pub fn handle(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> PaginationEvent {
        let outcome = self.apply(event);
        if outcome.is_applied() {
            self.sync(context);
        }
        if outcome.is_changed() && self.url {
            context.navigate(self.current_url());
        }
        outcome
    }

    /// 把当前页码与条数写回 store。浏览器写进来的原始值因此被规范后的值覆盖。
    pub fn sync(&self, context: &mut EventContext<'_>) {
        context.write_field(self.field_path(KEY_PAGE), Value::from(self.page));
        context.write_field(self.field_path(KEY_PER_PAGE), Value::from(self.per_page));
    }

    fn parse(&self, event: &ComponentEvent) -> Option<Request> {
        match &event.operation {
            ComponentOperation::Call { params, .. } => (event.target == self.page_action())
                .then(|| Request::Page(params.first().and_then(unsigned))),
            ComponentOperation::Update { value } => {
                let key = event
                    .target
                    .strip_prefix("field:")?
                    .strip_prefix(PAGINATION_FIELD_ROOT)?
                    .strip_prefix('.')?
                    .strip_prefix(self.name.as_str())?
                    .strip_prefix('.')?;
                match key {
                    KEY_PAGE => Some(Request::Page(unsigned(value))),
                    KEY_PER_PAGE => Some(Request::PerPage(unsigned(value))),
                    _ => None,
                }
            }
        }
    }
}

/// 浏览器回传的数字可能是 JSON 数字，也可能是下拉与输入框的文本。
fn unsigned(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .map(|number| number.min(u64::from(u32::MAX)) as u32)
}
