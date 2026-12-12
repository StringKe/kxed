use super::choice::choice_style;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, Color, ElementKind, IntoClosure,
};
use crate::sdui::{
    write_el, write_void_el, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr,
};

pub struct Toggle {
    pub(super) field: Field,
    checked: Closure<bool>,
    on_icon: Option<Closure<PreEscaped<String>>>,
    off_icon: Option<Closure<PreEscaped<String>>>,
    on_color: Option<Color>,
    off_color: Option<Color>,
}

impl Toggle {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TOGGLE);
        field.assets = std::mem::take(&mut field.assets).styles([choice_style()]);
        Self {
            field,
            checked: Closure::value(false),
            on_icon: None,
            off_icon: None,
            on_color: None,
            off_color: None,
        }
    }

    pub fn checked(mut self, checked: impl IntoClosure<bool>) -> Self {
        self.checked = checked.into_closure();
        self
    }

    /// 打开状态的图标。两端图标都渲染成 input 之后的兄弟节点，由 `:checked` 兄弟选择器决定哪一端被强调，因此不需要 JS。
    pub fn on_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.on_icon = Some(icon.into_closure());
        self
    }

    pub fn off_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.off_icon = Some(icon.into_closure());
        self
    }

    /// 打开状态的轨道颜色。inline 自定义属性注入，未设置时回落到主题主色。
    pub fn on_color(mut self, color: Color) -> Self {
        self.on_color = Some(color);
        self
    }

    pub fn off_color(mut self, color: Color) -> Self {
        self.off_color = Some(color);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, checked) = self.field.bind_bool(&self.checked, ctx);
        let ctx = prepared.ctx();
        let mut input = prepared
            .choice_control_attributes(ChoiceControlKind::Switch)
            .id(&prepared.name)
            .attr("type", "checkbox")
            .name(&prepared.name)
            .role("switch");
        if let Some(track) = self.track_style() {
            input = input.attr("style", track);
        }
        if checked {
            input = input.boolean("checked", true);
        }
        let icons = self.resolve_state_icons(&ctx);
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                write_void_el(s.buf, "input", &input);
                for (kind, icon) in &icons {
                    let span_attrs = AttrBag::new()
                        .class(kind.default_classes())
                        .aria("hidden", "true");
                    write_el(s, "span", &span_attrs, |s| {
                        icon.render_to(s);
                    });
                }
            }),
            FieldChrome::Boolean,
            Some(ElementKind::TOGGLE_FIELD.default_classes()),
            sink,
        );
    }

    fn track_style(&self) -> Option<String> {
        let declarations: Vec<String> = [
            ("--kxed-toggle-on", self.on_color),
            ("--kxed-toggle-off", self.off_color),
        ]
        .into_iter()
        .filter_map(|(property, color)| {
            color.map(|color| format!("{property}:{}", color.css_var()))
        })
        .collect();
        (!declarations.is_empty()).then(|| declarations.join(";"))
    }

    /// 两端图标必须排在 input 之后：CSS 兄弟选择器只能向后看。
    fn resolve_state_icons(&self, ctx: &ClosureCtx<'_>) -> Vec<(ElementKind, PreEscaped<String>)> {
        [
            (ElementKind::TOGGLE_ON, self.on_icon.as_ref()),
            (ElementKind::TOGGLE_OFF, self.off_icon.as_ref()),
        ]
        .into_iter()
        .filter_map(|(kind, icon)| Some((kind, icon?.get(ctx))))
        .collect()
    }
}

field_builders!(Toggle);
