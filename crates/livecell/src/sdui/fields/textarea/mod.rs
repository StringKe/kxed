//! Textarea 字段。自适应高度用 CSS `field-sizing: content`，不引入测量脚本，因此 morph 之后高度不需要重新计算。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{view, AttrBagExt, RenderSink};

pub struct Textarea {
    pub(super) field: Field,
    value: Closure<String>,
    rows: Closure<u16>,
    cols: Option<Closure<u16>>,
    autosize: Closure<bool>,
    min_rows: Option<Closure<u16>>,
    max_rows: Option<Closure<u16>>,
    without_grammarly: Closure<bool>,
}

impl Textarea {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXTAREA),
            value: Closure::value(String::new()),
            rows: Closure::value(4),
            cols: None,
            autosize: Closure::value(false),
            min_rows: None,
            max_rows: None,
            without_grammarly: Closure::value(false),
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

    /// 高度跟随内容，在 `min_rows`（缺省 1 行）与 `max_rows`（缺省不限）之间伸缩，超出上限出滚动条；开启后 `rows` 不再生效。
    pub fn autosize(self) -> Self {
        self.autosize_if(true)
    }

    pub fn autosize_if(mut self, autosize: impl IntoClosure<bool>) -> Self {
        self.autosize = autosize.into_closure();
        self
    }

    /// autosize 下的最少行数。
    pub fn min_rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.min_rows = Some(rows.into_closure());
        self
    }

    /// autosize 下的最多行数。
    pub fn max_rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.max_rows = Some(rows.into_closure());
        self
    }

    /// 关掉 Grammarly 注入。它会往控件里插节点，morph 每次 patch 都要重新对齐这些外来节点。
    pub fn without_grammarly(self) -> Self {
        self.without_grammarly_if(true)
    }

    pub fn without_grammarly_if(mut self, off: impl IntoClosure<bool>) -> Self {
        self.without_grammarly = off.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let mut textarea = prepared
            .control_attributes()
            .id(&prepared.name)
            .name(&prepared.name);
        if let Some(cols) = &self.cols {
            textarea = textarea.attr("cols", cols.get(&ctx).max(1).to_string());
        }
        if self.autosize.get(&ctx) {
            let limits: Vec<String> = [("min", &self.min_rows), ("max", &self.max_rows)]
                .into_iter()
                .filter_map(|(edge, rows)| {
                    let rows = rows.as_ref()?.get(&ctx).max(1);
                    Some(format!("--kxed-textarea-{edge}-rows: {rows}"))
                })
                .collect();
            textarea = textarea
                .class(ElementKind::TEXTAREA_AUTOSIZE.default_classes())
                .attr("rows", "1");
            if !limits.is_empty() {
                textarea = textarea.attr("style", limits.join("; "));
            }
        } else {
            textarea = textarea.attr("rows", self.rows.get(&ctx).max(1).to_string());
        }
        if self.without_grammarly.get(&ctx) {
            textarea = textarea
                .data("gramm", "false")
                .data("gramm_editor", "false")
                .data("enable-grammarly", "false");
        }
        prepared.wrap(
            view! { <textarea ..textarea>{&value}</textarea> },
            FieldChrome::Input,
            None,
            sink,
        );
    }
}

field_builders!(Textarea);

#[cfg(test)]
mod tests;
