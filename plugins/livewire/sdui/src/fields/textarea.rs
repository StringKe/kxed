//! Textarea 字段。自适应高度用 CSS `field-sizing: content`，不引入测量脚本，
//! 因此 morph 之后高度不需要重新计算。

use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlTextarea, ToHtml};

pub struct Textarea {
    pub(super) field: Field,
    value: Closure<String>,
    rows: Closure<u16>,
    cols: Option<Closure<u16>>,
    autosize: Closure<bool>,
    disable_grammarly: Closure<bool>,
}

impl Textarea {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXTAREA),
            value: Closure::value(String::new()),
            rows: Closure::value(4),
            cols: None,
            autosize: Closure::value(false),
            disable_grammarly: Closure::value(false),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.rows = rows.into_closure();
        self
    }

    pub fn cols(mut self, cols: impl IntoClosure<u16>) -> Self {
        self.cols = Some(cols.into_closure());
        self
    }

    /// 高度跟随内容。`rows` 仍然生效，作为 `field-sizing` 下的最小高度。
    pub fn autosize(self) -> Self {
        self.autosize_if(true)
    }

    pub fn autosize_if(mut self, autosize: impl IntoClosure<bool>) -> Self {
        self.autosize = autosize.into_closure();
        self
    }

    /// 关掉 Grammarly 注入。它会往控件里插节点，morph 每次 patch 都要重新对齐这些外来节点。
    pub fn disable_grammarly(self) -> Self {
        self.disable_grammarly_if(true)
    }

    pub fn disable_grammarly_if(mut self, disable: impl IntoClosure<bool>) -> Self {
        self.disable_grammarly = disable.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let ctx = prepared.ctx();
        let mut textarea = HtmlTextarea::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .name(&prepared.name)
            .rows(self.rows.get(&ctx).max(1))
            .child(Html::text(&value));
        if let Some(cols) = &self.cols {
            textarea = textarea.cols(cols.get(&ctx).max(1));
        }
        if self.autosize.get(&ctx) {
            textarea = textarea.class(ElementKind::TEXTAREA_AUTOSIZE.default_classes());
        }
        if self.disable_grammarly.get(&ctx) {
            textarea = textarea
                .data("gramm", "false")
                .data("gramm_editor", "false")
                .data("enable-grammarly", "false");
        }
        prepared.wrap(textarea.to_html(), FieldChrome::Input, None)
    }
}

field_builders!(Textarea);

#[cfg(test)]
mod tests;
