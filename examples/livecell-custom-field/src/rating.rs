//! 星级评分字段。schema 层没有这个字段类型，它整个定义在 example crate 里，
//! 只用 `kxed-livecell-sdui` 的公开类型、公开宏与 `SchemaComponent` trait 接入。

use kxed::plugins::livecell::sdui::elements::{HtmlDiv, HtmlInput, HtmlLabel, ToHtml};
use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, Field, FieldChrome, Html, IntoClosure,
    PreparedField, SchemaComponent,
};
use kxed::plugins::livecell::style;

/// 应用自有的主题槽位。容器槽位用 `ElementKind::new` 不叠加基类，
/// 星标输入用 `ElementKind::input_control` 让 `Field::new` 先写入 kxed-input，
/// 因此自定义控件与内置 `TEXT_INPUT` 共用同一套输入外观，主题只需为新 class 补样式。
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

/// 每颗星是一个真实 radio 控件，`choice_control_attributes` 把默认 class、required、disabled、
/// 只读、aria 关联与 live 绑定一次性交给它，自定义字段不重写这些语义。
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
