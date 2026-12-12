use crate::sdui::schema::{
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{
    render_to_string, write_el, write_void_el, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr,
};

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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (mut prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let list_id = format!("{}-list", prepared.name);
        let input_type = self.input_type.get(&ctx);
        let mut input = prepared
            .control_attributes()
            .id(&prepared.name)
            .attr("type", &input_type)
            .name(&prepared.name)
            .attr("value", &value);
        if let Some(autocomplete) = &self.autocomplete {
            let value = autocomplete.get(&ctx);
            if value == "off" && input_type != "password" {
                input = input.attr("data-1p-ignore", "true");
            }
            input = input.attr("autocomplete", value);
        }
        if let Some(inputmode) = &self.inputmode {
            input = input.attr("inputmode", inputmode.get(&ctx));
        }
        if let Some(min) = &self.min {
            input = input.attr("min", min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.attr("max", max.get(&ctx));
        }
        if let Some(step) = &self.step {
            input = input.attr("step", step.get(&ctx));
        }
        if let Some(minlength) = &self.minlength {
            input = input.attr("minlength", minlength.get(&ctx).to_string());
        }
        if let Some(maxlength) = &self.maxlength {
            input = input.attr("maxlength", maxlength.get(&ctx).to_string());
        }
        if !self.datalist.is_empty() {
            input = input.attr("list", &list_id);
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
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                write_void_el(s.buf, "input", &input);
                if !datalist.is_empty() {
                    let list_attrs = AttrBag::new().id(&list_id);
                    write_el(s, "datalist", &list_attrs, |s| {
                        for option in &datalist {
                            let opt_attrs = AttrBag::new().attr("value", option);
                            write_el(s, "option", &opt_attrs, |_| {});
                        }
                    });
                }
            }),
            FieldChrome::Input,
            None,
            sink,
        );
    }
}

pub(super) fn reveal_button(ctx: &crate::sdui::ClosureCtx<'_>) -> String {
    let show = ctx.sdui("sdui-password-show");
    let hide = ctx.sdui("sdui-password-hide");
    let show_js = serde_json::to_string(&show).expect("show label serializes");
    let hide_js = serde_json::to_string(&hide).expect("hide label serializes");
    let toggle_label = format!("reveal ? {hide_js} : {show_js}");
    let attrs = AttrBag::new()
        .attr("type", "button")
        .attr("tabindex", "-1")
        .class(ElementKind::PASSWORD_REVEAL.default_classes())
        .attr("x-on:click", "reveal=!reveal")
        .attr("aria-pressed", "false")
        .attr(":aria-pressed", "reveal ? 'true' : 'false'")
        .attr("aria-label", &show)
        .attr(":aria-label", &toggle_label)
        .attr("title", &show)
        .attr(":title", &toggle_label);
    render_to_string(|s| {
        write_el(s, "button", &attrs, |s| {
            crate::sdui::icons::eye_with_class("kxed-icon-eye").render_to(s);
            crate::sdui::icons::eye_off_with_class("kxed-icon-eye-off").render_to(s);
        });
    })
}

field_builders!(TextInput);

#[cfg(test)]
mod tests {
    use super::TextInput;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::SchemaComponentExt;
    use crate::Locale;

    #[test]
    fn revealable_toggles_localized_show_and_hide_labels() {
        let field = TextInput::make("secret").password().revealable();

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html =
            field.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None));
        assert!(zh_html.contains("aria-label=\"显示\""), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye"), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye-off"), "{zh_html}");
        assert!(
            zh_html.contains(":aria-label=\"reveal ? &quot;隐藏&quot; : &quot;显示&quot;\""),
            "{zh_html}"
        );

        let en = Locale::parse("en").unwrap();
        let en_html =
            field.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None));
        assert!(en_html.contains("aria-label=\"Show\""), "{en_html}");
        assert!(
            en_html.contains(":aria-label=\"reveal ? &quot;Hide&quot; : &quot;Show&quot;\""),
            "{en_html}"
        );
    }
}
