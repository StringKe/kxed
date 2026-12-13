//! 详情页扩展能力：主标题一键复制按钮与内嵌关联子表渲染组装。

use super::ViewPage;
use crate::fly::i18n;
use crate::fly::resource::{hook_bridge, EmbeddedRelation, ResourceContract, ResourcePage};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{Language, Lazy, RenderCtx, RenderSink, SchemaNode, SchemaRender, Style, Text};
use serde_json::Value;

/// 详情页标题复制配置。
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
        let heading = heading.to_owned();
        Some(SchemaNode::view(Lazy(move |sink: &mut RenderSink<'_>| {
            crate::sdui::bundles::push_ui_extras(sink);
            let (heading, copy_word, aria_label) = (&heading, &copy_word, &aria_label);
            sink.render(kxed_view::view! {
                <button
                    type="button"
                    class="kxed-copy-button"
                    data-kxed-copy=&heading
                    data-livecell-copy=&heading
                    aria-label=&aria_label
                >
                    {&copy_word}
                </button>
            });
        })))
    }
}

/// 详情页正常态正文组装：派生资源作用域、渲染 `detail` 与可选内嵌关联子表并接入全部 `View*`/`Relations*` 钩子。
pub(super) fn render_view_ready<R: ResourceContract>(
    page: &ViewPage<R>,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let slug = hook_bridge::resource_slug::<R>();
    let ctx = hook_bridge::resource_ctx(ctx, &slug, HookResourcePageKind::View, None);
    let owner = page.id.as_ref().map(ToString::to_string);
    let relation_hooks = (!page.relations.is_empty())
        .then(|| hook_bridge::collect_relations_hooks(&page.resource, &ctx, &page.record));
    page.chrome().render(
        &ctx,
        Lazy(|s: &mut crate::RenderSink<'_>| {
            crate::fly::resource::render_secret_reveal(&ctx, page.revealed_secret.as_ref(), s);
            hook_bridge::render_view_body(
                &page.resource,
                &ctx,
                &page.record,
                Lazy(|detail_sink: &mut crate::RenderSink<'_>| {
                    ctx.render(R::detail(&page.record), detail_sink)
                }),
                Lazy(|rel_sink: &mut crate::RenderSink<'_>| {
                    if let Some(hooks) = &relation_hooks {
                        page.relations
                            .render(ctx, owner.as_deref(), hooks, rel_sink);
                    }
                }),
                s,
            );
        }),
        sink,
    );
}

pub(crate) fn merge_styles(mut base: Vec<Style>, extra: Vec<Style>) -> Vec<Style> {
    base.extend(extra);
    base
}

impl<R: ResourceContract> ViewPage<R> {
    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self.default_title = false;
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

    pub fn edit_label(mut self, label: impl Into<Text>) -> Self {
        self.edit_label = label.into();
        self
    }

    /// 去掉页头的编辑链接。
    pub fn without_edit(mut self) -> Self {
        self.editable = false;
        self
    }

    /// 去掉页头的删除动作，删除事件也一并拒绝。
    pub fn without_delete(mut self) -> Self {
        self.deletable = false;
        self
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

    /// 在详情页主标题旁显示一键复制按钮（带 `data-kxed-copy` 与无障碍 `aria-label`）。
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

    pub(super) fn take_revealed_secret(&mut self, viewer: &crate::sdui::Viewer) {
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
    }

    pub(super) fn fail(&mut self, error: crate::fly::resource::ResourceError) {
        self.access = crate::fly::resource::ResourceAccess::none();
        self.record = Value::Null;
        self.actions.clear();
        self.relations.clear();
        self.revealed_secret = None;
        self.error = Some(error);
    }
}
