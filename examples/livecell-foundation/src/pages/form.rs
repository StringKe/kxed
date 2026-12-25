use super::contact;
use kxed::plugins::livecell::sdui::{
    Action, ActionGroup, Autocomplete, AutocompleteOption, Builder, BuilderType, Checkbox,
    DeleteAction, EditAction, FileUpload, KeyValue, Link, Menu, MenuItem, Modal, RenderCtx,
    Repeater, Schema, SchemaRender, Select, SelectOption, Slider, Step, TagsInput, TextInput,
    ViewAction, Wizard,
};
use kxed::prelude::*;
use kxed::view::{View, view};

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

/// 国家到城市选项：弹窗里选国家后服务端据此回写城市。
pub(super) const CITIES: &[(&str, &[(&str, &str)])] = &[
    ("cn", &[("bj", "Beijing"), ("sh", "Shanghai")]),
    ("jp", &[("tokyo", "Tokyo"), ("osaka", "Osaka")]),
    ("us", &[("nyc", "New York"), ("sf", "San Francisco")]),
];

/// 弹窗表单，服务端回写联动样本：选国家后 `PageA::event` 经 `write_field` 改城市值，渲染按当前国家换城市选项。
fn relocate(country: &str) -> Action {
    let countries = CITIES
        .iter()
        .map(|(code, _)| SelectOption::new(*code, code.to_uppercase()));
    let cities = CITIES
        .iter()
        .find(|(code, _)| *code == country)
        .into_iter()
        .flat_map(|(_, cities)| cities.iter())
        .map(|(value, label)| SelectOption::new(*value, *label));
    Action::make("relocate").label("Relocate").modal(
        Modal::make("Relocate").schema(
            Schema::new()
                .component(TextInput::make("note").label("Note").live())
                .component(
                    Select::make("country")
                        .label("Country")
                        .options(countries)
                        .live(),
                )
                .component(Select::make("city").label("City").options(cities).live()),
        ),
    )
}

pub fn page_a<'a>(ctx: RenderCtx<'a>, name: &'a str, country: &str) -> impl View + 'a {
    // 单用户演示的 avatar 只检查 token 结构。attachment 直传存储，按租户验签。
    let avatar = FileUpload::make("avatar")
        .label("Avatar")
        .accept("image/*")
        .unverified_tokens();
    let attachment = FileUpload::make("attachment")
        .label("Attachment")
        .direct()
        .verify_token(crate::direct_storage::accepts);
    let members = Repeater::make("members")
        .label("Members")
        .schema(Schema::new().component(TextInput::make("email").live()));
    let content = Builder::make("content")
        .label("Content")
        .types([BuilderType::new("hero", "Hero")
            .schema(Schema::new().component(TextInput::make("headline").live()))]);
    let status = Select::make("status")
        .label("Status")
        .options([
            SelectOption::new("open", "Open"),
            SelectOption::new("closed", "Closed"),
        ])
        .searchable()
        .live();
    let onboarding = Wizard::make("onboarding").steps([
        Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
        Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
    ]);
    let save = Action::make("save")
        .label("Save")
        .modal(Modal::make("Save profile").description("Persist the current server state"));
    let relocate = relocate(country);

    view! {
        {ctx.render(TextInput::make("name").label("Name").value(name).required().live())}
        {ctx.render(contact::schema())}
        {ctx.render_ref(&avatar)}
        {ctx.render_ref(&attachment)}
        {ctx.render_ref(&members)}
        {ctx.render(KeyValue::make("headers").label("Headers").live())}
        {ctx.render(TagsInput::make("tags").label("Tags").live())}
        {ctx.render_ref(&content)}
        {ctx.render_ref(&status)}
        {ctx.render(country_schema())}
        {ctx.render_ref(&onboarding)}
        {ctx.render(Checkbox::make("agree").label("Agree").live())}
        {ctx.render(Slider::make("volume").label("Volume").live())}
        {ctx.render_ref(&save)}
        {ctx.render_ref(&relocate)}
        {ctx.render(record_actions())}
        {page_links()}
    }
}

/// 带分组标题的菜单，浏览器回归据此核对菜单项与分组标题的内边距，以及禁用链接不导航、漫游时被跳过。
fn page_links() -> Menu {
    Menu::make("Page links").variant_default().group(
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
    .variant_default()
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
