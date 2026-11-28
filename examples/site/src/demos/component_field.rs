//! 自定义组件指南的基础例子：一个带单位后缀的时长输入字段，以及承载它的 live 组件。

use super::Demo;
use kxed::plugins::livecell::sdui::elements::{HtmlInput, ToHtml};
use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::*;

const FILE: &str = include_str!("component_field.rs");

pub const DEMOS: &[Demo] = &[Demo::live("component/duration-field", FILE, || {
    ComponentBox::new(Booking::default())
})];

// demo: component/duration-field
const DURATION_INPUT: ElementKind = ElementKind::input_control("app-duration");

pub struct Duration {
    field: Field,
    value: Closure<String>,
    unit: Closure<String>,
}

impl Duration {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, DURATION_INPUT),
            value: Closure::value(String::new()),
            unit: Closure::value("分钟".to_string()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn unit(mut self, unit: impl IntoClosure<String>) -> Self {
        self.unit = unit.into_closure();
        self
    }
}

impl SchemaComponent for Duration {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (mut prepared, text) = self.field.bind(&self.value, context);
        let unit = self.unit.get(&prepared.ctx());
        prepared.set_suffix_if_absent(Closure::value(Html::text(&unit)));
        let control = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .inputmode("numeric")
            .name(&prepared.name)
            .value(&text)
            .to_html();
        prepared.wrap(control, FieldChrome::Input, None)
    }
}

field_builders!(Duration);

#[derive(Default)]
struct Booking {
    minutes: String,
}

impl LiveComponent for Booking {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "field:booking_minutes" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.minutes = event.payload["value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !self.minutes.is_empty() && self.minutes.parse::<u32>().is_err() {
            ctx.add_error("booking_minutes", "只能填整数分钟");
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            Section::make("时段").schema(
                Schema::new().component(
                    Duration::make("booking_minutes")
                        .label("时长")
                        .helper_text("整数分钟")
                        .unit("分钟")
                        .value(self.minutes.clone())
                        .required()
                        .live(),
                ),
            ),
        )
    }
}
// end
