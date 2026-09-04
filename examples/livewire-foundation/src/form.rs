use kxed::plugins::livewire::sdui::{
    Action, Builder, BuilderType, Checkbox, ClosureCtx, FileUpload, Html, KeyValue, Modal,
    RenderContext, Repeater, Schema, SchemaRender, Select, SelectOption, Slider, Step, TagsInput,
    TextInput, Wizard,
};

const COUNTRIES: &[(&str, &str)] = &[
    ("ae", "United Arab Emirates"),
    ("au", "Australia"),
    ("cn", "China"),
    ("de", "Germany"),
    ("fr", "France"),
    ("gb", "United Kingdom"),
    ("jp", "Japan"),
    ("us", "United States"),
];

pub fn page_a(context: RenderContext<'_>, name: &str) -> Html {
    Html::fragment([
        context.render(
            TextInput::make("name")
                .label("Name")
                .value(name)
                .required()
                .live(),
        ),
        context.render(FileUpload::make("avatar").label("Avatar").accept("image/*")),
        context.render(
            Repeater::make("members")
                .label("Members")
                .schema(Schema::new().component(TextInput::make("email").live())),
        ),
        context.render(KeyValue::make("headers").label("Headers").live()),
        context.render(TagsInput::make("tags").label("Tags").live()),
        context.render(
            Builder::make("content")
                .label("Content")
                .types([BuilderType::new("hero", "Hero")
                    .schema(Schema::new().component(TextInput::make("headline").live()))]),
        ),
        context.render(
            Select::make("status")
                .label("Status")
                .options([
                    SelectOption::new("open", "Open"),
                    SelectOption::new("closed", "Closed"),
                ])
                .searchable()
                .live(),
        ),
        context.render(
            Select::make("country")
                .label("Country")
                .remote_search()
                .options_with(country_options)
                .has_more(country_has_more)
                .live(),
        ),
        context.render(Wizard::make("onboarding").steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
        ])),
        context.render(Checkbox::make("agree").label("Agree").live()),
        context.render(Slider::make("volume").label("Volume").live()),
        context.render(
            Action::make("save")
                .label("Save")
                .modal(Modal::make("Save profile").description("Persist the current server state")),
        ),
    ])
}

fn country_query(ctx: &ClosureCtx<'_>) -> String {
    ctx.get("country:search")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_lowercase()
}

fn country_matches(ctx: &ClosureCtx<'_>) -> Vec<(&'static str, &'static str)> {
    let query = country_query(ctx);
    COUNTRIES
        .iter()
        .copied()
        .filter(|(_, label)| query.is_empty() || label.to_lowercase().contains(&query))
        .collect()
}

fn country_options(ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let page = ctx
        .get("country:page")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    country_matches(ctx)
        .into_iter()
        .skip(page.saturating_mul(3))
        .take(3)
        .map(|(value, label)| SelectOption::new(value, label))
        .collect()
}

fn country_has_more(ctx: &ClosureCtx<'_>) -> bool {
    let page = ctx
        .get("country:page")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    country_matches(ctx).len() > (page + 1).saturating_mul(3)
}
