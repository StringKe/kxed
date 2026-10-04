//! 页面把自定义字段与内置字段放进同一个 `Schema`，证明扩展点不需要注册表。

use crate::rating::Rating;
use kxed::plugins::livecell::sdui::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, RenderContext,
    Schema,
    SchemaRender, Section, TextInput,
};

#[derive(Default)]
pub struct Feedback {
    rating: String,
    summary: String,
}

impl LiveComponent for Feedback {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            let value = event.payload["value"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match event.target.as_str() {
                "field:rating" => {
                    self.rating = value;
                    if self.rating.is_empty() {
                        context.invalidate("rating", "Rating is required");
                    }
                }
                "field:summary" => self.summary = value,
                target => return Err(LiveError::not_found(format!("unknown event {target}"))),
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Custom field")))
            .child(context.render(self.form()))
            .child(
                HtmlP::new()
                    .data("selected-rating", &self.rating)
                    .child(Html::text(&format!("selected {}", self.rating))),
            )
            .to_html()
    }
}

impl Feedback {
    fn form(&self) -> Section {
        Section::make("Feedback")
            .description("Rating 是 example 自带的字段类型")
            .schema(
                Schema::new()
                    .component(
                        Rating::make("rating")
                            .stars(5)
                            .value(self.rating.clone())
                            .label("Rating")
                            .helper_text("1 到 5 颗星")
                            .required()
                            .live(),
                    )
                    .component(
                        TextInput::make("summary")
                            .label("Summary")
                            .value(self.summary.clone())
                            .live(),
                    ),
            )
    }
}
