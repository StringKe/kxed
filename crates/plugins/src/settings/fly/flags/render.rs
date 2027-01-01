//! 功能开关管理页的 SDUI 渲染：每个分类是一个分节，用 `Section` 的类名取得后台的灰底区块外观；每个开关是其中一张白面板，生效态和范围覆写入口见 `row`。

use super::row::render_feature;
use super::{FeatureSummary, FeaturesPage};
use kxed_core::audit::Actor;
use kxed_livecell::fly::sdui::i18n::Builtin;
use kxed_livecell::fly::sdui::{
    Alert, EmptyState, PageLanguage, RenderCtx, RenderSsr, ResourcePage, SchemaRender, Style, View,
    Viewer,
};
use serde_json::Value;
use std::sync::OnceLock;

pub(super) const SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("hi", include_str!("hi.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];

pub(super) fn page_style() -> Style {
    kxed_livecell::style!(file: "src/settings/fly/flags/features.css")
}

pub(super) fn messages() -> &'static Builtin {
    static MESSAGES: OnceLock<Builtin> = OnceLock::new();
    MESSAGES.get_or_init(|| Builtin::new(SOURCES).expect("features page catalogs parse"))
}

pub(super) fn text(page: &impl PageLanguage, key: &str) -> String {
    messages().text(page, key)
}

pub(super) fn parse_bool(raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => matches!(text.as_str(), "true" | "on" | "1"),
        _ => false,
    }
}

pub(super) fn viewer_actor(viewer: &Viewer) -> Actor {
    let guard = viewer.guard().unwrap_or("user");
    let subject = viewer.impersonator().or_else(|| viewer.subject());
    subject
        .and_then(|id| Actor::new(guard, id).ok())
        .unwrap_or_else(Actor::system)
}

struct Group<'a> {
    title: String,
    items: Vec<&'a FeatureSummary>,
}

/// 组按组内第一个开关的出现顺序排列；没有分类的开关归入最后一个「其他」组。
fn group_items<'a>(page: &'a FeaturesPage, other_title: String) -> Vec<Group<'a>> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    let mut other = Vec::new();
    for item in &page.items {
        let category = page
            .shared
            .metas
            .get(&item.name)
            .and_then(|meta| meta.category.as_deref())
            .or(item.category.as_deref());
        match category {
            Some(title) => match groups.iter_mut().find(|group| group.title == title) {
                Some(group) => group.items.push(item),
                None => groups.push(Group {
                    title: title.to_owned(),
                    items: vec![item],
                }),
            },
            None => other.push(item),
        }
    }
    if !other.is_empty() {
        groups.push(Group {
            title: other_title,
            items: other,
        });
    }
    groups
}

pub(super) fn render_page<'a>(ctx: RenderCtx<'a>, page: &'a FeaturesPage) -> impl RenderSsr + 'a {
    let title = text(&ctx, "features-title");
    let error = page
        .error
        .as_ref()
        .map(|error| ctx.render(Alert::error(error.clone())));
    let empty = page.items.is_empty().then(|| {
        ctx.render(
            EmptyState::make()
                .title(text(&ctx, "features-empty"))
                .description(text(&ctx, "features-empty-description")),
        )
    });
    let groups = render_groups(ctx, page);
    ResourcePage::make(title.clone())
        .title(title)
        .subheading(text(&ctx, "features-subheading"))
        .render(ctx, (error, empty, groups))
}

fn render_groups<'a>(ctx: RenderCtx<'a>, page: &'a FeaturesPage) -> impl View + 'a {
    let groups = group_items(page, text(&ctx, "features-category-other"));
    kxed_view::view! {
        <div class="kxed-features-groups">
            @for group in &groups key=group.title.as_str() {
                <section class="kxed-section kxed-features-group" data-kxed-surface="auto">
                    <div class="kxed-section-header">
                        <h2>{group.title.as_str()}</h2>
                    </div>
                    <div class="kxed-section-body">
                        @for item in &group.items key=item.name.as_str() {
                            {render_feature(ctx, page, item)}
                        }
                    </div>
                </section>
            }
        </div>
    }
}
