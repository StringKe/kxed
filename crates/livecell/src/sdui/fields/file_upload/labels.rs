//! 上传列表的按钮文案。按钮名带上文件名，各条目的同类按钮因此可分辨。

use crate::sdui::fields::item_button_label;
use crate::sdui::schema::{Closure, ClosureCtx};

pub(super) struct FileLabels {
    pub(super) delete: FileLabel,
    pub(super) download: FileLabel,
    pub(super) move_up: FileLabel,
    pub(super) move_down: FileLabel,
}

pub(super) struct FileLabel {
    /// 不带文件名的文案：调用方声明的，或内置默认。
    pub(super) text: String,
    /// 内置默认时带 `{ $item }` 的消息键；调用方声明的文案没有占位，文件名直接接在后面。
    item_key: Option<&'static str>,
}

impl FileLabel {
    pub(super) fn resolve(
        ctx: &ClosureCtx<'_>,
        custom: Option<&Closure<String>>,
        key: &str,
        item_key: &'static str,
    ) -> Self {
        match custom {
            Some(custom) => Self {
                text: custom.get(ctx),
                item_key: None,
            },
            None => Self {
                text: ctx.sdui(key),
                item_key: Some(item_key),
            },
        }
    }

    pub(super) fn named(&self, ctx: &ClosureCtx<'_>, name: &str) -> String {
        match self.item_key {
            _ if name.is_empty() => self.text.clone(),
            Some(key) => item_button_label(ctx, key, name),
            None => format!("{} {name}", self.text),
        }
    }
}
