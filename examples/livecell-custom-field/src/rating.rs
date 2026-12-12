//! 星级评分自定义字段：在示例包内仅使用 `kxed-livecell`（`sdui` feature）的公开类型、宏与 `SchemaComponent` trait 接入。

use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    AssetCollector, ChoiceControlKind, Closure, ClosureCtx, ElementKind, Field, FieldChrome,
    HtmlBuffer, IntoClosure, Lazy, PreEscaped, PreparedField, RenderSink, RenderSsr as _,
    SchemaComponent,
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
        let mut group_buf = HtmlBuffer::new();
        let mut group_assets = AssetCollector::new();
        {
            let prepared_ref = &prepared;
            let selected_ref = selected.as_str();
            let mut group_sink = RenderSink::new(&mut group_buf, &mut group_assets);
            view! {
                <div class={group_class} role="radiogroup">
                    {Lazy::new(|sink: &mut RenderSink<'_>| {
                        for star in 1..=stars {
                            star_option(prepared_ref, star, selected_ref, sink);
                        }
                    })}
                </div>
            }
            .render_to(&mut group_sink);
        }
        sink.merge_assets(&group_assets.finish());
        prepared.wrap(
            PreEscaped(group_buf.into_string()),
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

/// 每颗星是一个原生 radio 控件，由 `choice_control_attributes` 统一注入默认 class、必填、禁用、只读、aria 关联与 live 绑定属性。
fn star_option(prepared: &PreparedField<'_>, star: u8, selected: &str, sink: &mut RenderSink<'_>) {
    let value = star.to_string();
    let id = format!("{}-{star}", prepared.name);
    let key = format!("star:{}:{value}", prepared.name);
    let attrs = prepared.choice_control_attributes(ChoiceControlKind::Radio);
    let is_checked = selected == value;
    view! {
        <label for={id.as_str()} class="demo-rating-option" data-livecell-key={key.as_str()}>
            <input
                ..attrs
                id={id.as_str()}
                type="radio"
                name={prepared.name.as_str()}
                value={value.as_str()}
                checked={is_checked}
            >
            {value.as_str()}
        </label>
    }
    .render_to(sink);
}

field_builders!(Rating);
