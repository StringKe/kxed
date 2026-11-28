//! 星级评分自定义字段：在示例包内仅使用 `kxed-livecell`（`sdui` feature）的公开类型、宏与 `SchemaComponent` trait 接入。

use kxed::plugins::livecell::sdui::elements::{HtmlDiv, HtmlInput, HtmlLabel, ToHtml};
use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, Field, FieldChrome, Html, IntoClosure,
    PreparedField, SchemaComponent,
};
use kxed::plugins::livecell::style;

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
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = self.field.bind(&self.value, ctx);
        let options = (1..=self.stars)
            .map(|star| star_option(&prepared, star, &selected))
            .collect::<Vec<_>>();
        let group = HtmlDiv::new()
            .class(RATING_GROUP.default_classes())
            .role("radiogroup")
            .children(options)
            .to_html();
        prepared.wrap(group, FieldChrome::Group, None)
    }
}

/// 每颗星是一个原生 radio 控件，由 `choice_control_attributes` 统一注入默认 class、必填、禁用、只读、aria 关联与 live 绑定属性。
fn star_option(prepared: &PreparedField<'_>, star: u8, selected: &str) -> Html {
    let value = star.to_string();
    let id = format!("{}-{star}", prepared.name);
    let mut input = HtmlInput::new()
        .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Radio))
        .id(&id)
        .r#type("radio")
        .name(&prepared.name)
        .value(&value);
    if selected == value {
        input = input.checked();
    }
    HtmlLabel::new()
        .r#for(id)
        .class("demo-rating-option")
        .data("livecell-key", format!("star:{}:{value}", prepared.name))
        .child(input)
        .child(Html::text(&value))
        .to_html()
}

field_builders!(Rating);
