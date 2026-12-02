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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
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

fn reveal_button(ctx: &crate::sdui::ClosureCtx<'_>) -> Html {
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::PASSWORD_REVEAL.default_classes())
        .attr("x-on:click", "reveal=!reveal")
        .attr(":aria-pressed", "reveal")
        .child(Html::text(&ctx.sdui("sdui-password-show")))
        .to_html()
}

field_builders!(TextInput);
