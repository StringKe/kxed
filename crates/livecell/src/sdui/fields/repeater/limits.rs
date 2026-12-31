//! 条数上下限：挡住新增、删除按钮，同时注册服务端规则。

use super::Repeater;
use super::actions::item_count;
use crate::sdui::schema::{IntoClosure, validation::Rule};

impl Repeater {
    /// 条数下限。同时挡住删除按钮并注册一条服务端规则，去掉按钮属性也绕不过判定。
    pub fn min_items(mut self, minimum: usize) -> Self {
        self.min_items = Some(minimum);
        self.field
            .rules
            .push(Rule::custom_with_key("min_items", move |value, ctx| {
                if item_count(value) >= minimum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(
                    ctx,
                    "sdui-rule-min-items",
                    minimum,
                ))
            }));
        self
    }

    /// 条数上限，可以是随 schema state 变化的闭包。同时挡住新增按钮并注册一条服务端规则。
    pub fn max_items(mut self, maximum: impl IntoClosure<usize>) -> Self {
        let maximum = maximum.into_closure();
        self.max_items = Some(maximum.clone());
        self.field
            .rules
            .push(Rule::custom_with_key("max_items", move |value, ctx| {
                let maximum = maximum.get(ctx);
                if item_count(value) <= maximum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(
                    ctx,
                    "sdui-rule-max-items",
                    maximum,
                ))
            }));
        self
    }
}
