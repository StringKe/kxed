use crate::sdui::schema::{
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlButton, HtmlDatalist, HtmlInput, HtmlOption, ToHtml};

pub struct TextInput {
    pub(super) field: Field,
    value: Closure<String>,
    input_type: Closure<String>,
    autocomplete: Option<Closure<String>>,
    inputmode: Option<Closure<String>>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    step: Option<Closure<String>>,
    minlength: Option<Closure<usize>>,
    maxlength: Option<Closure<usize>>,
    datalist: Vec<Closure<String>>,
    revealable: Closure<bool>,
}

impl TextInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            value: Closure::value(String::new()),
            input_type: Closure::value("text".to_string()),
            autocomplete: None,
            inputmode: None,
            min: None,
            max: None,
            step: None,
            minlength: None,
            maxlength: None,
            datalist: Vec::new(),
            revealable: Closure::value(false),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn email(self) -> Self {
        self.input_type("email")
    }
    /// password 默认按敏感字段处理：明文不进 store 快照，也不带 restore 标记。
    /// 需要保留恢复行为时在 `.password()` 之后显式调用 `.restorable()`。
    pub fn password(mut self) -> Self {
        self.field.sensitive = true;
        self.input_type("password")
    }
    pub fn numeric(self) -> Self {
        self.input_type("number")
    }
    pub fn integer(mut self) -> Self {
        self.step = Some(Closure::value("1".to_string()));
        self.input_type("number")
    }
    pub fn tel(self) -> Self {
        self.input_type("tel")
    }
    pub fn url(self) -> Self {
        self.input_type("url")
    }
    pub fn search(self) -> Self {
        self.input_type("search")
    }

    pub fn input_type(mut self, input_type: impl IntoClosure<String>) -> Self {
        self.input_type = input_type.into_closure();
        self
    }
    pub fn autocomplete(mut self, autocomplete: impl IntoClosure<String>) -> Self {
        self.autocomplete = Some(autocomplete.into_closure());
        self
    }
    pub fn inputmode(mut self, inputmode: impl IntoClosure<String>) -> Self {
        self.inputmode = Some(inputmode.into_closure());
        self
    }
    pub fn min_value(mut self, min: impl IntoClosure<String>) -> Self {
        let min = min.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinValue(min.clone()));
        self.min = Some(min);
        self
    }
    pub fn max_value(mut self, max: impl IntoClosure<String>) -> Self {
        let max = max.into_closure();
        self.field
            .set_constraint(FieldConstraint::MaxValue(max.clone()));
        self.max = Some(max);
        self
    }
    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = Some(step.into_closure());
        self
    }
    pub fn min_length(mut self, minlength: impl IntoClosure<usize>) -> Self {
        let minlength = minlength.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinLength(minlength.clone()));
        self.minlength = Some(minlength);
        self
    }
    pub fn max_length(mut self, maxlength: impl IntoClosure<usize>) -> Self {
        let maxlength = maxlength.into_closure();
        self.field
            .set_constraint(FieldConstraint::MaxLength(maxlength.clone()));
        self.maxlength = Some(maxlength);
        self
    }
    pub fn datalist(mut self, options: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.datalist
            .extend(options.into_iter().map(IntoClosure::into_closure));
        self
    }
    pub fn revealable(self) -> Self {
        self.revealable_if(true)
    }
    pub fn revealable_if(mut self, revealable: impl IntoClosure<bool>) -> Self {
        self.revealable = revealable.into_closure();
        self.field.wrapper_data = Closure::value("{reveal:false}".to_string());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (mut prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let list_id = format!("{}-list", prepared.name);
        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type(self.input_type.get(&ctx))
            .name(&prepared.name)
            .value(&value);
        if let Some(autocomplete) = &self.autocomplete {
            input = input.autocomplete(autocomplete.get(&ctx));
        }
        if let Some(inputmode) = &self.inputmode {
            input = input.inputmode(inputmode.get(&ctx));
        }
        if let Some(min) = &self.min {
            input = input.min(min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.max(max.get(&ctx));
        }
        if let Some(step) = &self.step {
            input = input.step(step.get(&ctx));
        }
        if let Some(minlength) = &self.minlength {
            input = input.minlength(minlength.get(&ctx));
        }
        if let Some(maxlength) = &self.maxlength {
            input = input.maxlength(maxlength.get(&ctx));
        }
        if !self.datalist.is_empty() {
            input = input.list(&list_id);
        }
        let revealable = self.revealable.get(&ctx);
        let datalist = self
            .datalist
            .iter()
            .map(|option| option.get(&ctx))
            .collect::<Vec<_>>();
        if revealable {
            input = input.attr(":type", "reveal ? 'text' : 'password'");
            prepared.set_suffix_if_absent(Closure::new(reveal_button));
        }
        let mut control = input.to_html();
        if !datalist.is_empty() {
            let options = datalist
                .into_iter()
                .map(|option| HtmlOption::new().value(option).to_html());
            control = Html::fragment([
                control,
                HtmlDatalist::new().id(list_id).children(options).to_html(),
            ]);
        }
        prepared.wrap(control, FieldChrome::Input, None)
    }
}

const EYE_ICON_SVG: &str = r#"<svg class="kxed-icon-eye" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>"#;
const EYE_OFF_ICON_SVG: &str = r#"<svg class="kxed-icon-eye-off" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9.88 9.88a3 3 0 1 0 4.24 4.24"/><path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68"/><path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61"/><line x1="2" x2="22" y1="2" y2="22"/></svg>"#;

fn reveal_button(ctx: &crate::sdui::ClosureCtx<'_>) -> Html {
    let show = ctx.sdui("sdui-password-show");
    let hide = ctx.sdui("sdui-password-hide");
    let show_js = serde_json::to_string(&show).expect("show label serializes");
    let hide_js = serde_json::to_string(&hide).expect("hide label serializes");
    let toggle_label = format!("reveal ? {hide_js} : {show_js}");
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::PASSWORD_REVEAL.default_classes())
        .attr("x-on:click", "reveal=!reveal")
        .attr("aria-pressed", "false")
        .attr(":aria-pressed", "reveal ? 'true' : 'false'")
        .attr("aria-label", &show)
        .attr(":aria-label", &toggle_label)
        .attr("title", &show)
        .attr(":title", &toggle_label)
        .child(Html::dangerously_from_raw(EYE_ICON_SVG))
        .child(Html::dangerously_from_raw(EYE_OFF_ICON_SVG))
        .to_html()
}

field_builders!(TextInput);

#[cfg(test)]
mod tests {
    use super::TextInput;
    use crate::sdui::schema::ClosureCtx;
    use crate::Locale;

    #[test]
    fn revealable_toggles_localized_show_and_hide_labels() {
        let field = TextInput::make("secret").password().revealable();

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&zh, None))
            .into_string();
        assert!(zh_html.contains("aria-label=\"显示\""), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye"), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye-off"), "{zh_html}");
        assert!(
            zh_html.contains(":aria-label=\"reveal ? &quot;隐藏&quot; : &quot;显示&quot;\""),
            "{zh_html}"
        );

        let en = Locale::parse("en").unwrap();
        let en_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&en, None))
            .into_string();
        assert!(en_html.contains("aria-label=\"Show\""), "{en_html}");
        assert!(
            en_html.contains(":aria-label=\"reveal ? &quot;Hide&quot; : &quot;Show&quot;\""),
            "{en_html}"
        );
    }
}
