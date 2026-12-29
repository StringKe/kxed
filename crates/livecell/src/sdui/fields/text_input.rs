use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, PreparedField,
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
};
use crate::sdui::{AttrBagExt, RenderSink, RenderSsr, view};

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
    /// `None` 表示没有显式声明，由 `password()` 决定。
    revealable: Option<Closure<bool>>,
    monospace: bool,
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
            revealable: None,
            monospace: false,
        }
    }

    /// 输入用等宽字（`--kxed-font-mono`），适合标识、编码、前缀与路径。
    pub fn monospace(mut self) -> Self {
        self.monospace = true;
        self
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
    /// 自带显示密码键，`revealable_if(false)` 关掉。
    pub fn password(mut self) -> Self {
        self.field.sensitive = true;
        if self.revealable.is_none() {
            self = self.revealable();
        }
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

    closure_builders! {
        input_type(input_type: String);
        autocomplete(autocomplete: String) => Some;
        inputmode(inputmode: String) => Some;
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
        self.revealable = Some(revealable.into_closure());
        self.field.wrapper_data = Closure::value(REVEAL_SCOPE.to_string());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (mut prepared, value) = self.field.bind(&self.value, ctx);
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        let ctx = prepared.ctx();
        let list_id = format!("{}-list", prepared.name);
        let input_type = self.input_type.get(&ctx);
        let mut input = prepared
            .control_attributes()
            .id(&prepared.name)
            .attr("type", &input_type)
            .name(&prepared.name)
            .attr("value", &value);
        // 网址、邮箱、数字这类输入不是正文，方向不随语言变。
        if input_type == "text" {
            input = crate::sdui::rich_text::content_attributes(input);
        }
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
        if self.monospace {
            input = input.data("kxed-monospace", "");
        }
        let revealable = self.revealable.as_ref().is_some_and(|on| on.get(&ctx));
        let datalist = self
            .datalist
            .iter()
            .map(|option| option.get(&ctx))
            .collect::<Vec<_>>();
        if revealable {
            input = input.attr(":type", "reveal ? 'text' : 'password'");
            // 锁定集合里的子字段不出任何按钮，单独只读的字段仍可查看。
            if !prepared.field().is_disabled(&ctx) && ctx.lock().is_none() {
                let button = reveal_button(&prepared);
                prepared.set_suffix_if_absent(Closure::value(button));
            }
        }
        // 关掉显示键的密码框外壳仍带 `REVEAL_SCOPE`，脚本跟着外壳走。
        let scoped = self.revealable.is_some();
        let list_id_ref = list_id.as_str();
        let datalist_ref = &datalist;
        let control = view! {
            <input ..input>
            @if !datalist_ref.is_empty() {
                <datalist id={list_id_ref}>
                    @for option in datalist_ref key=option.as_str() {
                        <option value={option}></option>
                    }
                </datalist>
            }
        };
        prepared.wrap_control(
            FieldChrome::Input,
            |s| {
                if scoped {
                    crate::sdui::bundles::push_sdui_components(s);
                }
                control.render_to(s);
            },
            sink,
        );
    }
}

/// 带显示键的字段外壳的作用域，TextInput 与 SecretInput 共用。
pub(super) const REVEAL_SCOPE: &str = "kxedReveal()";

pub(super) fn reveal_button(prepared: &PreparedField<'_>) -> String {
    // mousedown 取消默认行为，鼠标点击后焦点留在输入框。
    let button = super::reveal::button(&prepared.name_with_label("sdui-password-show"))
        .alpine("x-on:click", "toggleReveal()")
        .alpine("x-on:mousedown.prevent", "")
        .alpine(":aria-pressed", "reveal ? 'true' : 'false'");
    super::reveal::html(&button)
}

field_builders!(TextInput);

#[cfg(test)]
mod tests {
    use super::TextInput;
    use crate::Locale;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::schema::ClosureCtx;

    #[test]
    fn reveal_toggle_is_focusable_action_icon_and_hidden_when_disabled() {
        let ctx = ClosureCtx::empty();
        let html = TextInput::make("secret")
            .password()
            .revealable()
            .render_schema_to_string(&ctx);
        let start = html.find("<button").expect("reveal button");
        let tag = &html[start..start + html[start..].find('>').unwrap()];
        for needle in [
            "kxed-action-icon",
            "kxed-button-subtle",
            "kxed-color-gray",
            "kxed-reveal-toggle",
            "aria-pressed=\"false\"",
        ] {
            assert!(tag.contains(needle), "{needle}: {tag}");
        }
        assert!(html.contains(":aria-pressed="), "{html}");
        // 键盘要能到达：原生按钮不写 tabindex 即在 Tab 序里。
        assert!(!tag.contains("tabindex"), "{tag}");
        assert!(tag.contains("type=\"button\""), "{tag}");
        assert!(tag.contains("aria-label="), "{tag}");
        assert!(html.contains("x-on:mousedown.prevent"), "{html}");

        let disabled = TextInput::make("secret")
            .password()
            .revealable()
            .disabled()
            .render_schema_to_string(&ctx);
        assert!(
            !disabled.contains("<button") && !disabled.contains("kxed-reveal-toggle"),
            "{disabled}"
        );
    }

    #[test]
    fn reveal_toggle_keeps_a_fixed_name_with_the_field_label() {
        let field = TextInput::make("secret")
            .label("新密码")
            .password()
            .revealable();

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = field.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None));
        assert!(zh_html.contains("aria-label=\"显示新密码\""), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye"), "{zh_html}");
        assert!(zh_html.contains("kxed-icon-eye-off"), "{zh_html}");
        // 状态由 aria-pressed 表达，名称不随开合切换。
        assert!(!zh_html.contains(":aria-label="), "{zh_html}");
        assert!(!zh_html.contains("data-kxed-hide-label"), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = field.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None));
        assert!(en_html.contains("aria-label=\"Show 新密码\""), "{en_html}");
    }
}
