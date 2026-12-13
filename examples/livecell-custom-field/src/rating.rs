//! 星级评分自定义字段：在示例包内仅使用 `kxed-livecell`（`sdui` feature）的公开类型、宏与 `SchemaComponent` trait 接入。

use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    AttrBag, ChoiceControlKind, Closure, ClosureCtx, ElementKind, Field, FieldChrome, IntoClosure,
    RenderSink, SchemaComponent, View,
};
use kxed::plugins::livecell::style;
use kxed::view::view;

/// 应用自有的主题槽位：容器使用 `ElementKind::new`，星标控件使用 `ElementKind::input_control` 复用 `kxed-input` 外观，主题只需补充新 class 样式。
const RATING_GROUP: ElementKind = ElementKind::new("demo-rating");
const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

pub struct Rating {
    field: Field,
    value: Closure<String>,
    stars: u8,
}

impl Rating {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, RATING_STAR),
            value: Closure::value(String::new()),
            stars: 5,
        }
        .style(style!(file: "assets/rating.css"))
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn stars(mut self, stars: u8) -> Self {
        self.stars = stars;
        self
    }
}

impl SchemaComponent for Rating {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, selected) = self.field.bind(&self.value, ctx);
        let stars = self.stars;
        let group_class = RATING_GROUP.default_classes();
        let attrs = prepared.choice_control_attributes(ChoiceControlKind::Radio);
        let name = prepared.name.as_str();
        let group = view! {
            <div class={group_class} role="radiogroup">
                @for star in 1..=stars key=star {
                    {star_option(name, &attrs, star, &selected)}
                }
            </div>
        };
        prepared.wrap(group, FieldChrome::Group, None, sink);
    }
}

/// 每颗星是一个原生 radio 控件，由 `choice_control_attributes` 统一注入默认 class、必填、禁用、只读、aria 关联与 live 绑定属性。
fn star_option<'a>(name: &'a str, attrs: &'a AttrBag, star: u8, selected: &str) -> impl View + 'a {
    let value = star.to_string();
    let id = format!("{name}-{star}");
    let key = format!("star:{name}:{value}");
    let is_checked = selected == value;
    view! {
        <label for={id.as_str()} class="demo-rating-option" data-livecell-key={key.as_str()}>
            <input
                ..attrs
                id={id.as_str()}
                type="radio"
                name={name}
                value={value.as_str()}
                checked={is_checked}
            >
            {value.as_str()}
        </label>
    }
}

field_builders!(Rating);
