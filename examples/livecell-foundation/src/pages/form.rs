use super::contact;
use kxed::plugins::livecell::sdui::{
    Action, ActionGroup, Autocomplete, AutocompleteOption, Builder, BuilderType, Checkbox,
    DeleteAction, EditAction, FileUpload, Html, KeyValue, Link, Menu, MenuItem, Modal, RenderCtx,
    Repeater, Schema, SchemaRender, Select, SelectOption, Slider, Step, TagsInput, TextInput,
    ViewAction, Wizard,
};
use kxed::prelude::*;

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
        ctx.render(country_schema()),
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

/// 一组行级动作收进一个下拉分组。两个 modal 用同名 `reason` 字段，状态各自落在 `$modal:<key>` 命名空间下，互不覆盖。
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

/// 远程选项的国家下拉，搜索与「加载更多」由 `PageA::event` 交给 `FormState::options` 调用 `country_options`。
pub(super) fn country_schema() -> Schema {
    Schema::new().component(
        Select::make("country")
            .label("Country")
            .remote(country_options)
            .live(),
    )
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CountryOption {
    pub value: String,
    pub label: String,
}

/// 国家选项，每页 3 条；已选值不在本页时也一并带回标签。
#[query(name = "countries.options", public)]
pub(super) async fn country_options(
    _ctx: &AppCtx,
    input: OptionsInput,
) -> Result<Collection<CountryOption>, AppErr> {
    let search = input.search.to_lowercase();
    let matches: Vec<_> = COUNTRIES
        .iter()
        .filter(|(_, label)| search.is_empty() || label.to_lowercase().contains(&search))
        .collect();
    let page = input.page_number();
    let rows = matches
        .iter()
        .skip((page as usize - 1) * 3)
        .take(3)
        .map(|(value, label)| CountryOption {
            value: (*value).to_owned(),
            label: (*label).to_owned(),
        })
        .collect();
    Ok(Collection::from_list(rows, matches.len() as u64, page, 3))
}
