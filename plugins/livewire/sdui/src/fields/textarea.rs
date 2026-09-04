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
}

impl Textarea {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXTAREA),
            value: Closure::value(String::new()),
            rows: Closure::value(4),
            cols: None,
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
        prepared.wrap(textarea.to_html(), FieldChrome::Input, None)
    }
}

field_builders!(Textarea);
