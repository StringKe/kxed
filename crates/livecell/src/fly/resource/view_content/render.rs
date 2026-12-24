//! 详情页 `view_content` 渲染：按声明顺序输出主题页签与激活主题下的 `Detail` / `Schema` / 多张 `EmbeddedRelation` 区块。

use super::{with_view_tab_query, ViewBlock, ViewContentState};
use crate::fly::i18n;
use crate::fly::resource::hook_bridge;
use crate::sdui::{push_style, RenderCtx, RenderSink, Schema, SchemaRender};
use kxed_view::{view, Lazy};

impl<O: Clone + Send + Sync + 'static> ViewContentState<O> {
    pub(crate) fn render(
        &self,
        ctx: RenderCtx<'_>,
        owner_id: Option<&str>,
        detail: impl Fn() -> Schema,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        let Some(content) = &self.content else {
            return false;
        };
        if content.is_empty() || self.owner.is_none() {
            return false;
        }
        crate::sdui::bundles::push_ui_extras(sink);
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        let active_tab = &content.tabs()[self.active];
        let active_slug = active_tab.slug();
        let child_ctx = hook_bridge::with_parent_id(ctx, owner_id);

        let tab_items: Vec<(String, String, &str, &str)> = content
            .tabs()
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let (url, _) = with_view_tab_query(&self.path, self.query.as_deref(), tab.slug());
                let label = i18n::label(&self.language, tab.label());
                let selected = if index == self.active {
                    "true"
                } else {
                    "false"
                };
                (url, label, tab.slug(), selected)
            })
            .collect();

        let panel_body = Lazy::new(|s: &mut RenderSink<'_>| {
            for block in active_tab.blocks() {
                match block {
                    ViewBlock::Detail => {
                        let rendered = ctx.render(detail());
                        s.render(view! {
                            <div class="kxed-view-block" data-kxed-view-block="detail">
                                {&rendered}
                            </div>
                        });
                    }
                    ViewBlock::Schema(schema) => {
                        let rendered = ctx.render(schema.clone());
                        s.render(view! {
                            <div class="kxed-view-block" data-kxed-view-block="schema">
                                {&rendered}
                            </div>
                        });
                    }
                    ViewBlock::Relation(slug) => {
                        let Some(child) = self.mounted.get(slug) else {
                            continue;
                        };
                        let block_attr = format!("relation:{slug}");
                        let title = self
                            .relations
                            .get(slug)
                            .map(|rel| i18n::label(&self.language, rel.label()))
                            .unwrap_or_else(|| slug.clone());
                        let badge = self.badges.get(slug).copied().flatten();
                        s.render(view! {
                            <section
                                class="kxed-view-block kxed-view-relation-block"
                                data-kxed-view-block=&block_attr
                                data-kxed-relation=slug
                            >
                                <h2 class="kxed-view-relation-heading">
                                    <span>{&title}</span>
                                    @if let Some(count) = badge {
                                        <span
                                            class="kxed-badge"
                                            data-kxed-relation-badge=slug
                                            data-variant="light"
                                        >
                                            {count}
                                        </span>
                                    }
                                </h2>
                                {Lazy::new(|inner: &mut RenderSink<'_>| {
                                    child.render(child_ctx, inner);
                                })}
                            </section>
                        });
                    }
                }
            }
        });

        sink.render(view! {
            <div class="kxed-tabs kxed-view-content" data-kxed-view-content="true">
                <div class="kxed-tab-list" role="tablist" data-livecell-tabs="">
                    @for (url, label, slug, selected) in &tab_items key=*slug {
                        <a
                            href=url
                            class="kxed-tab"
                            role="tab"
                            aria-selected=*selected
                            data-livecell-navigate="true"
                            data-kxed-view-tab=*slug
                        >
                            <span>{label}</span>
                        </a>
                    }
                </div>
                <div
                    class="kxed-tab-panel"
                    role="tabpanel"
                    data-kxed-view-panel=active_slug
                >
                    {panel_body}
                </div>
            </div>
        });
        true
    }
}
