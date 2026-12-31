//! 详情页扩展能力：主标题一键复制按钮与内嵌关联子表渲染组装。

use super::ViewPage;
use crate::fly::i18n;
use crate::fly::resource::feedback::{delete_refused, notify_error};
use crate::fly::resource::{
    ACTION_DELETE, ACTION_DISMISS_FEEDBACK, EmbeddedRelation, ResourceContract, ResourceOperation,
    hook_bridge,
};
use crate::sdui::actions::CopyButton;
use crate::sdui::resource::closure_ctx;
use crate::sdui::schema::{ElementKind, SectionActions};
use crate::sdui::{
    ClosureCtx, EventCtx, Language, Lazy, RenderCtx, RenderSink, SchemaComponent, SchemaNode,
    SchemaRender, Style, Text,
};
use serde_json::Value;

#[derive(Clone, Default)]
pub(crate) struct CopyableHeading {
    enabled: bool,
    label: Option<Text>,
}

impl CopyableHeading {
    pub(crate) fn enable(&mut self) {
        self.enabled = true;
    }

    pub(crate) fn set_label(&mut self, label: Text) {
        self.enabled = true;
        self.label = Some(label);
    }

    pub(crate) fn render(&self, heading: &str, language: &Language) -> Option<SchemaNode> {
        if !self.enabled || heading.is_empty() {
            return None;
        }
        let copy_word = match &self.label {
            Some(label) => i18n::label(language, label),
            None => crate::sdui::i18n::builtin().text(language, "sdui-copy"),
        };
        let aria_label = match &self.label {
            Some(_) => copy_word.clone(),
            None => format!("{copy_word} {heading}"),
        };
        let copied_word = crate::sdui::i18n::builtin().text(language, "sdui-copied");
        let heading = heading.to_owned();
        Some(SchemaNode::view(Lazy(move |sink: &mut RenderSink<'_>| {
            CopyButton::make(heading.as_str())
                .label(copy_word.as_str())
                .aria_label(aria_label.as_str())
                .copied_label(copied_word.as_str())
                .render_with_context(&ClosureCtx::empty(), sink);
        })))
    }
}

/// 详情页沿用资源作用域，先收集关联子表钩子，再按 `PageSlots` 组装页头、摘要、正文/子表、侧栏与页脚。
pub(super) fn render_view_ready<R: ResourceContract>(
    page: &ViewPage<R>,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let owner = page.id.as_ref().map(ToString::to_string);
    let slots = crate::fly::resource::page_slots::resolve_page_slots(
        ctx,
        Some(&page.record),
        page.access,
        |slot_ctx| page.resource.view_slots(slot_ctx),
        page.slots.as_ref(),
    );
    let relation_hooks = (!page.view_content.is_active() && !page.relations.is_empty())
        .then(|| hook_bridge::collect_relations_hooks(&ctx, &page.record));
    let body = Lazy::new(|s| {
        crate::fly::resource::render_secret_reveal(&ctx, page.revealed_secret.as_ref(), s);
        page.feedback.render(&ctx, s);
        let sections = page
            .actions
            .section_actions(owner.as_deref().unwrap_or_default(), &page.record);
        let detail_ctx = closure_ctx(&ctx)
            .with_render_ctx(&ctx)
            .with_section_actions(Some(&sections));
        slots.render_content_in(
            &detail_ctx,
            |content_sink| {
                if page.view_content.is_active() {
                    hook_bridge::render_view_body(
                        &ctx,
                        &page.record,
                        || {
                            Lazy(|vc_sink: &mut crate::RenderSink<'_>| {
                                page.view_content.render(
                                    ctx,
                                    owner.as_deref(),
                                    &sections,
                                    || R::detail(&page.record),
                                    vc_sink,
                                );
                            })
                        },
                        Lazy(|_: &mut crate::RenderSink<'_>| {}),
                        content_sink,
                    );
                    return;
                }
                hook_bridge::render_view_body(
                    &ctx,
                    &page.record,
                    || (&detail_ctx).render(R::detail(&page.record)),
                    Lazy(|rel_sink: &mut crate::RenderSink<'_>| {
                        if let Some(hooks) = &relation_hooks {
                            page.relations
                                .render(ctx, owner.as_deref(), hooks, rel_sink);
                        }
                    }),
                    content_sink,
                );
            },
            s,
        );
        if !sections.unclaimed().is_empty() {
            sections.probe(&detail_ctx, |ctx, probe_sink| {
                let detail = || R::detail(&page.record);
                let content = |s: &mut RenderSink<'_>| {
                    if page.view_content.is_active() {
                        page.view_content.render_all_blocks(ctx, detail, s);
                    } else {
                        detail().render_schema(ctx, s);
                    }
                };
                slots.render_content_in(ctx, content, probe_sink);
            });
            render_unclaimed::<R>(&sections, &ctx, s);
        }
    });
    let chrome = slots.apply_to_page(page.chrome());
    sink.render(chrome.render(ctx, body));
}

/// 动作指定的分节不在页面里：多半是 `key` 写错，或者分节随记录没有声明。记日志并把动作留在正文末尾，操作员仍能用。
fn render_unclaimed<R: ResourceContract>(
    sections: &SectionActions,
    ctx: &RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    for (key, nodes) in sections.unclaimed() {
        tracing::error!(target: "kxed::livecell", resource = %R::label(), section = key, "in_detail_section() names a Section key this detail page does not render; its actions are shown after the page content");
        sink.render(crate::view! {
            <div class={ElementKind::RESOURCE_PAGE_ACTIONS.default_classes()}>
                @for node in nodes {
                    {ctx.render_ref(node)}
                }
            </div>
        });
    }
}

pub(crate) fn merge_styles(mut base: Vec<Style>, extra: Vec<Style>) -> Vec<Style> {
    base.extend(extra);
    base
}

impl<R: ResourceContract> ViewPage<R> {
    /// 逐块覆写详情页槽位（`header`/`actions`/`summary`/`content`/`sidebar`/`footer`），自动保留其余默认块与生命周期。
    pub fn slots<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::fly::resource::PageSlotCtx<'_>) -> crate::fly::resource::PageSlots
            + Send
            + Sync
            + 'static,
    {
        self.actions
            .merge_actions(crate::fly::resource::page_slots::probe_slot_actions(&f));
        self.slots = Some(std::sync::Arc::new(f));
        self
    }

    /// 固定标题。不设时标题就是 `ResourceContract::record_label`。
    pub fn heading(mut self, heading: impl Into<Text>) -> Self {
        self.copy.heading = Some(heading.into());
        self.auto_heading = false;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<Text>) -> Self {
        self.copy.subheading = Some(subheading.into());
        self
    }

    value_builders! {
        edit_label(label: impl Into<Text>) => edit_label = label.into();
        /// 去掉页头的编辑链接。
        without_edit() => editable = false;
        /// 去掉页头的删除动作，删除事件也一并拒绝。
        without_delete() => deletable = false;
    }

    pub fn resource(&self) -> &R {
        &self.resource
    }

    pub fn record(&self) -> &Value {
        &self.record
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    /// 在详情页主标题旁显示一键复制按钮（带 `data-livecell-copy` 与无障碍 `aria-label`）。
    pub fn copyable(mut self) -> Self {
        self.copyable.enable();
        self
    }

    /// 自定义详情页主标题复制按钮的文案与无障碍标签。
    pub fn copy_label(mut self, label: impl Into<Text>) -> Self {
        self.copyable.set_label(label.into());
        self
    }

    /// 在详情页下方追加一个内嵌关联子表 Tab，支持 `?relation=` 同步与懒加载。
    pub fn relation(mut self, relation: EmbeddedRelation<R::Id>) -> Self {
        self.relations.push(relation);
        self
    }

    /// 在详情页下方批量追加多个内嵌关联子表 Tab。
    pub fn relations(
        mut self,
        relations: impl IntoIterator<Item = EmbeddedRelation<R::Id>>,
    ) -> Self {
        for relation in relations {
            self.relations.push(relation);
        }
        self
    }

    /// 当前激活的内嵌关联子表 slug；未配置内嵌子表时为 `None`。
    pub fn active_relation(&self) -> Option<&str> {
        self.relations.active_slug()
    }

    /// 当前激活的 `view_content` 主题页签 slug；未启用 `view_content` 时为 `None`。
    pub fn active_view_tab(&self) -> Option<&str> {
        self.view_content.active_slug()
    }

    pub(super) fn take_revealed_secret(&mut self, viewer: &crate::sdui::Viewer) {
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
    }

    pub(super) fn take_operation_feedback(&mut self, viewer: &crate::sdui::Viewer) {
        self.feedback
            .replace_taken(self.resource.feedback(), viewer, ACTION_DISMISS_FEEDBACK);
    }

    pub(super) fn clear_pending_feedback(&self, viewer: &crate::sdui::Viewer) {
        if let Some(store) = self.resource.feedback() {
            store.clear(viewer);
        }
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        if !self.deletable
            || !self.resource.supports_delete()
            || !self.access.allows(ResourceOperation::Delete)
        {
            let denied = i18n::text(&ctx, "fly-operation-denied", &[]);
            ctx.notify("warning", denied);
            let ids = self.id.as_ref().map(ToString::to_string);
            crate::fly::resource::denied::refused::<R>("delete", ids).await;
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        if let Err(error) = &outcome {
            crate::fly::resource::denied::report::<R>(error, "delete", [id.to_string()]).await;
        }
        match outcome {
            Ok(()) => {
                crate::fly::resource::audit::record_mutation::<R>(
                    ctx.viewer(),
                    "delete",
                    [id.to_string()],
                    &Value::Null,
                )
                .await;
                let has_feedback = self
                    .resource
                    .feedback()
                    .is_some_and(|store| store.has_pending(ctx.viewer()));
                if !has_feedback {
                    let resource = R::localized_label(&ctx).into();
                    let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                    ctx.notify("success", deleted);
                }
                ctx.navigate(self.list.clone());
            }
            Err(error) => {
                self.clear_pending_feedback(ctx.viewer());
                if !delete_refused(ctx, ACTION_DELETE, &error) {
                    notify_error(ctx, &error);
                }
            }
        }
    }

    pub(super) fn report_error(
        &mut self,
        ctx: &mut EventCtx<'_>,
        error: crate::fly::resource::ResourceError,
    ) {
        if error.is_retryable() {
            notify_error(ctx, &error);
        } else {
            self.fail(error);
        }
    }

    pub(super) fn fail(&mut self, error: crate::fly::resource::ResourceError) {
        self.access = crate::fly::resource::ResourceAccess::none();
        self.record = Value::Null;
        self.trail.clear();
        self.actions.clear();
        self.relations.clear();
        self.view_content.clear();
        self.revealed_secret = None;
        self.feedback.clear();
        self.error = Some(error);
    }
}
