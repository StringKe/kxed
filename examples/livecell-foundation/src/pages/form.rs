use super::contact;
use kxed::plugins::livecell::sdui::{
    Action, ActionGroup, Autocomplete, AutocompleteOption, Builder, BuilderType, Checkbox,
    ClosureCtx, DeleteAction, EditAction, FileUpload, Html, KeyValue, Link, Menu, MenuItem, Modal,
    RenderCtx, Repeater, Schema, SchemaRender, Select, SelectOption, Slider, Step, TagsInput,
    TextInput, ViewAction, Wizard,
};
use kxed::serde_json;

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

pub fn page_a(ctx: RenderCtx<'_>, name: &str) -> Html {
    Html::fragment([
        ctx.render(
            TextInput::make("name")
                .label("Name")
                .value(name)
                .required()
                .live(),
        ),
        ctx.render(contact::schema()),
        // 单用户演示：上传 handler 不签 token，显式接受只过结构检查的 token；多租户应用挂 `verify_token`。
        ctx.render(
            FileUpload::make("avatar")
                .label("Avatar")
                .accept("image/*")
                .unverified_tokens(),
        ),
        // 字节直接 PUT 进存储，不经过 Livecell 上传端点；回报换来的 token 按租户验签。
        ctx.render(
            FileUpload::make("attachment")
                .label("Attachment")
                .direct()
                .verify_token(crate::direct_storage::accepts),
        ),
        ctx.render(
            Repeater::make("members")
                .label("Members")
                .schema(Schema::new().component(TextInput::make("email").live())),
        ),
        ctx.render(KeyValue::make("headers").label("Headers").live()),
        ctx.render(TagsInput::make("tags").label("Tags").live()),
        ctx.render(
            Builder::make("content")
                .label("Content")
                .types([BuilderType::new("hero", "Hero")
                    .schema(Schema::new().component(TextInput::make("headline").live()))]),
        ),
        ctx.render(
            Select::make("status")
                .label("Status")
                .options([
                    SelectOption::new("open", "Open"),
                    SelectOption::new("closed", "Closed"),
                ])
                .searchable()
                .live(),
        ),
        ctx.render(
            Select::make("country")
                .label("Country")
                .remote_search()
                .options_with(country_options)
                .has_more(country_has_more)
                .live(),
        ),
        ctx.render(Wizard::make("onboarding").steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
        ])),
        ctx.render(Checkbox::make("agree").label("Agree").live()),
        ctx.render(Slider::make("volume").label("Volume").live()),
        ctx.render(
            Action::make("save")
                .label("Save")
                .modal(Modal::make("Save profile").description("Persist the current server state")),
        ),
        ctx.render(record_actions()),
        page_links().render(),
    ])
}

/// 带分组标题的菜单，浏览器回归据此核对菜单项与分组标题的内边距，以及禁用链接不导航、漫游时被跳过。
fn page_links() -> Menu {
    Menu::make("Page links").group(
        "Browse",
        [
            MenuItem::link(Link::make("Users", "/users")),
            MenuItem::link(Link::make("Archive", "/archive").disabled()),
        ],
    )
}

/// 一组行级动作收进一个下拉分组。两个 modal 用同名 `reason` 字段，
/// 状态各自落在 `$modal:<key>` 命名空间下，互不覆盖。
fn record_actions() -> ActionGroup {
    ActionGroup::make([
        ViewAction::make(),
        EditAction::make().modal(
            Modal::make("Edit profile").schema(
                Schema::new()
                    .component(TextInput::make("reason").label("Reason").live())
                    .component(country_field()),
            ),
        ),
        DeleteAction::make().modal(
            Modal::make("Delete profile")
                .description("This cannot be undone")
                .schema(Schema::new().component(TextInput::make("reason").label("Reason").live())),
        ),
    ])
    .label("Record actions")
}

/// 放在 Modal 底部的建议浮层：四项比面板剩余高度长，又留在 800px 高的视口内。
fn country_field() -> Autocomplete {
    Autocomplete::make("country")
        .label("Country")
        .min_chars(0)
        .limit(4)
        .suggestions(
            COUNTRIES
                .iter()
                .map(|(code, label)| AutocompleteOption::new(*code).label(*label)),
        )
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
