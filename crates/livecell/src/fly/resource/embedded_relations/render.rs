use super::{EmbeddedRelationsState, with_relation_query};
use crate::fly::i18n;
use crate::fly::resource::hook_bridge::{self, RelationsHooks};
use crate::sdui::{RenderCtx, RenderSink, RenderSsr, icons, push_style};
use kxed_view::{Lazy, view};

/// 单张关联子表的标题带：表格图标、关联名称与角标。
pub(in crate::fly::resource) fn relation_heading<'a>(
    title: &'a str,
    slug: &'a str,
    badge: Option<usize>,
) -> impl RenderSsr + 'a {
    view! {
        <h2 class="kxed-view-relation-heading">
            <span class="kxed-table-heading-icon" aria-hidden="true">{icons::table()}</span>
            <span>{title}</span>
            @if let Some(count) = badge {
                <span class="kxed-badge" data-kxed-relation-badge=slug data-variant="light">
                    {count}
                </span>
            }
        </h2>
    }
}

impl<O: Clone + Send + Sync + 'static> EmbeddedRelationsState<O> {
    /// 只有一张子表时用标题带写明名称，多张时标题带里是页签。
    pub(crate) fn render(
        &self,
        ctx: RenderCtx<'_>,
        owner_id: Option<&str>,
        hooks: &RelationsHooks,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        if self.tabs.is_empty() || self.owner.is_none() {
            return false;
        }
        sink.render(&hooks.before);
        crate::sdui::bundles::push_ui_extras(sink);
        let active_slug = self.active_slug().unwrap_or_default();
        let child_ctx = hook_bridge::with_parent_id(ctx, owner_id);
        let child = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(child) = self.mounted.get(self.active).and_then(Option::as_ref) {
                child.render(child_ctx, s);
            }
        });
        if let [only] = self.tabs.as_slice() {
            let title = i18n::label(&self.language, &only.label);
            let badge = self.badges.first().copied().flatten();
            sink.render(view! {
                <section
                    class="kxed-embedded-relations kxed-view-relation-block"
                    data-kxed-embedded-relations="true"
                    data-kxed-relation-panel=active_slug
                >
                    {&hooks.tabs_start}
                    {relation_heading(&title, active_slug, badge)}
                    {&hooks.tabs_end}
                    {&child}
                </section>
            });
            sink.render(&hooks.after);
            return true;
        }
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        let tab_items: Vec<(String, String, &str, &str, Option<usize>)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let (url, _) = with_relation_query(&self.path, self.query.as_deref(), &tab.slug);
                let label = i18n::label(&self.language, &tab.label);
                let selected = if index == self.active {
                    "true"
                } else {
                    "false"
                };
                let badge = self.badges.get(index).copied().flatten();
                (url, label, tab.slug.as_str(), selected, badge)
            })
            .collect();

        sink.render(view! {
            <div
                class="kxed-tabs kxed-embedded-relations kxed-view-relation-block"
                data-kxed-embedded-relations="true"
            >
                <div class="kxed-tab-list" role="tablist" data-livecell-tabs="">
                    {&hooks.tabs_start}
                    @for (url, label, slug, selected, badge) in &tab_items key=*slug {
                        <a
                            href=url
                            class="kxed-tab"
                            role="tab"
                            aria-selected=*selected
                            data-livecell-navigate="true"
                            data-kxed-relation=*slug
                        >
                            <span>{label}</span>
                            @if let Some(count) = *badge {
                                <span
                                    class="kxed-badge"
                                    data-kxed-relation-badge=*slug
                                    data-variant="light"
                                >
                                    {count}
                                </span>
                            }
                        </a>
                    }
                    {&hooks.tabs_end}
                </div>
                <div
                    class="kxed-tab-panel"
                    role="tabpanel"
                    data-kxed-relation-panel=active_slug
                >
                    {&child}
                </div>
            </div>
        });
        sink.render(&hooks.after);
        true
    }
}
