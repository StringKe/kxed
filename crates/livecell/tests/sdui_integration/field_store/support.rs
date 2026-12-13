use kxed_livecell::sdui::*;

pub(super) struct OwnedFields;

impl LiveComponent for OwnedFields {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: kxed_livecell::sdui::RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        (
            ctx.render(
                Repeater::make("members")
                    .schema(Schema::new().component(TextInput::make("email").live())),
            ),
            ctx.render(
                Select::make("status")
                    .options([
                        SelectOption::new("open", "Open"),
                        SelectOption::new("closed", "Closed"),
                    ])
                    .searchable(),
            ),
            ctx.render(Wizard::make("onboarding").steps([
                Step::make("Profile").schema(Schema::new().component(TextInput::make("name"))),
                Step::make("Team").schema(Schema::new().component(TextInput::make("role"))),
            ])),
            ctx.render(KeyValue::make("headers").live()),
            ctx.render(TagsInput::make("tags").live()),
            ctx.render(
                Builder::make("content").types([BuilderType::new("hero", "Hero")
                    .schema(Schema::new().component(TextInput::make("headline").live()))]),
            ),
            ctx.render(Checkbox::make("agree").live()),
            ctx.render(Toggle::make("enabled").live()),
            ctx.render(Slider::make("volume").live()),
            ctx.render(
                Radio::make("choice")
                    .options([RadioOption::new("a", "A"), RadioOption::new("b", "B")])
                    .live(),
            ),
        )
    }
}

pub(super) fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap()
}
