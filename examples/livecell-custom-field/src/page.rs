//! 页面把自定义字段与内置字段放进同一个 `Schema`，证明扩展点不需要注册表。

use crate::rating::Rating;
use kxed::plugins::livecell::sdui::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, RenderCtx, Schema,
    SchemaRender, Section, TextInput,
};

#[derive(Default)]
pub struct Feedback {
    rating: String,
    summary: String,
}

impl LiveComponent for Feedback {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let value = event.payload["value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        match event.target.as_str() {
            "field:rating" => {
                if let Err(message) = self.set_rating(value) {
                    ctx.add_error("rating", message);
                }
            }
            "field:summary" => self.summary = value,
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Custom field")))
            .child(ctx.render(self.form()))
            .child(
                HtmlP::new()
                    .data("selected-rating", &self.rating)
                    .child(Html::text(&format!("selected {}", self.rating))),
            )
            .to_html()
    }
}

impl Feedback {
    fn set_rating(&mut self, value: String) -> Result<(), &'static str> {
        if value.is_empty() {
            return Err("Rating is required");
        }
        if !matches!(value.as_str(), "1" | "2" | "3" | "4" | "5") {
            return Err("Rating must be between 1 and 5");
        }
        self.rating = value;
        Ok(())
    }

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

#[cfg(test)]
mod tests {
    use super::Feedback;

    #[test]
    fn rating_accepts_only_the_declared_stars() {
        let mut feedback = Feedback::default();
        for value in ["1", "2", "3", "4", "5"] {
            assert_eq!(feedback.set_rating(value.to_owned()), Ok(()));
            assert_eq!(feedback.rating, value);
        }
    }

    #[test]
    fn invalid_rating_preserves_the_previous_selection() {
        let mut feedback = Feedback::default();
        feedback.set_rating("3".to_owned()).unwrap();
        for value in ["", "0", "6", "99", "-1", "1.5", "01", " 3", "three"] {
            assert!(feedback.set_rating(value.to_owned()).is_err(), "{value:?}");
            assert_eq!(feedback.rating, "3");
        }
        assert_eq!(feedback.set_rating("5".to_owned()), Ok(()));
        assert_eq!(feedback.rating, "5");
    }
}
