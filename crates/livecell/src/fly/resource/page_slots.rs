//! 标准资源页逐块替换（`PageSlots`）：允许只覆写 List/View/Create/Edit 页面的某一块
//! （`header`、`actions`、`summary`、`content`、`sidebar`、`footer`），自动保留其余默认块、
//! 权限校验、Action 派发、表单校验、弹窗状态与刷新机制。

use super::{ResourceAccess, ResourceAction, ResourcePage};
use crate::sdui::{
    ClosureCtx, IntoSchemaSlot, RenderCtx, RenderSink, Schema, SchemaSlot, Viewer,
    render_with_assets,
};
use serde_json::Value;
use std::sync::Arc;

/// 侧栏在宽屏双栏布局中的位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarPlacement {
    #[default]
    End,
    Start,
}

/// 标准页槽位构建上下文：提供当前渲染上下文、可信 `Viewer`、当前记录（View/Edit 有值）及权限摘要。
pub struct PageSlotCtx<'a> {
    pub render: RenderCtx<'a>,
    pub viewer: &'a Viewer,
    pub record: Option<&'a Value>,
    pub access: ResourceAccess,
}

/// 单个页面槽位的覆写指令，统一复用 `SchemaSlot` 留在 `RenderCtx` 内求值与收集资产。
#[derive(Clone, Default)]
pub enum SlotOverride {
    /// 保留框架默认块。
    #[default]
    Keep,
    /// 隐藏框架默认块。
    Hide,
    /// 整块替换为自定义内容。
    Replace(SchemaSlot),
    /// 在框架默认块之前插入自定义内容。
    Before(SchemaSlot),
    /// 在框架默认块之后追加自定义内容。
    After(SchemaSlot),
    /// 用自定义容器包裹框架默认块（回调参数为封装好的默认块 `SchemaSlot`）。
    Wrap(Arc<dyn Fn(SchemaSlot) -> SchemaSlot + Send + Sync>),
}

impl SlotOverride {
    pub const fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }

    fn merge(self, other: Self) -> Self {
        if other.is_keep() { self } else { other }
    }

    fn as_schema(&self) -> Option<Schema> {
        match self {
            Self::Replace(slot) | Self::Before(slot) | Self::After(slot) => {
                Some(Schema::new().component(slot.clone()))
            }
            Self::Wrap(wrap) => Some(Schema::new().component(wrap(SchemaSlot::empty()))),
            Self::Keep | Self::Hide => None,
        }
    }
}

/// 标准资源页的分块覆写配置。
#[derive(Clone, Default)]
pub struct PageSlots {
    pub header: SlotOverride,
    pub actions: SlotOverride,
    pub summary: SlotOverride,
    pub content: SlotOverride,
    pub sidebar: SlotOverride,
    pub footer: SlotOverride,
    pub sidebar_placement: SidebarPlacement,
}

/// 实例级页面槽位覆写回调类型。
pub(crate) type PageSlotsFn = Arc<dyn Fn(&PageSlotCtx<'_>) -> PageSlots + Send + Sync>;

impl PageSlots {
    pub fn new() -> Self {
        Self::default()
    }

    /// 替换页头内容（仍保留文档标题与页头前后全局钩子）。
    pub fn header<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.header = SlotOverride::Replace(content.into_schema_slot());
        self
    }

    /// 隐藏默认页头。
    pub fn without_header(mut self) -> Self {
        self.header = SlotOverride::Hide;
        self
    }

    /// 替换页头动作区（隐藏按钮不替代服务端授权）。
    pub fn actions<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.actions = SlotOverride::Replace(content.into_schema_slot());
        self
    }

    /// 隐藏默认页头动作区。
    pub fn without_actions(mut self) -> Self {
        self.actions = SlotOverride::Hide;
        self
    }

    /// 在默认页头动作区之前插入额外按钮/内容。
    pub fn before_actions<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.actions = SlotOverride::Before(content.into_schema_slot());
        self
    }

    /// 在默认页头动作区之后追加额外按钮/内容。
    pub fn after_actions<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.actions = SlotOverride::After(content.into_schema_slot());
        self
    }

    /// 设置页头下方、正文上方的摘要区块。
    pub fn summary<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.summary = SlotOverride::Replace(content.into_schema_slot());
        self
    }

    /// 替换页面主内容区。
    pub fn content<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.content = SlotOverride::Replace(content.into_schema_slot());
        self
    }

    /// 隐藏默认主内容区。
    pub fn without_content(mut self) -> Self {
        self.content = SlotOverride::Hide;
        self
    }

    /// 在默认主内容区之前插入内容（保留默认表格/详情/表单与全部事件）。
    pub fn before_content<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.content = SlotOverride::Before(content.into_schema_slot());
        self
    }

    /// 在默认主内容区之后追加内容。
    pub fn after_content<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.content = SlotOverride::After(content.into_schema_slot());
        self
    }

    /// 用自定义容器包裹默认主内容区，完整保留默认表单校验、弹窗与刷新。
    pub fn content_wrapper(
        mut self,
        wrap: impl Fn(SchemaSlot) -> SchemaSlot + Send + Sync + 'static,
    ) -> Self {
        self.content = SlotOverride::Wrap(Arc::new(wrap));
        self
    }

    /// 设置正文右侧侧栏（宽屏双栏，窄屏自动堆叠）。
    pub fn sidebar<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.sidebar = SlotOverride::Replace(content.into_schema_slot());
        self.sidebar_placement = SidebarPlacement::End;
        self
    }

    /// 设置正文左侧侧栏（宽屏双栏，窄屏自动堆叠）。
    pub fn sidebar_start<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.sidebar = SlotOverride::Replace(content.into_schema_slot());
        self.sidebar_placement = SidebarPlacement::Start;
        self
    }

    /// 设置页面底部区块。
    pub fn footer<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.footer = SlotOverride::Replace(content.into_schema_slot());
        self
    }

    /// 合并另一份槽位配置：非 `Keep` 项覆盖当前配置。
    pub fn merge(self, other: Self) -> Self {
        let sidebar_placement = if other.sidebar.is_keep() {
            self.sidebar_placement
        } else {
            other.sidebar_placement
        };
        Self {
            header: self.header.merge(other.header),
            actions: self.actions.merge(other.actions),
            summary: self.summary.merge(other.summary),
            content: self.content.merge(other.content),
            sidebar: self.sidebar.merge(other.sidebar),
            footer: self.footer.merge(other.footer),
            sidebar_placement,
        }
    }

    /// 没有覆写页头与动作区，默认正文也还在。
    pub(crate) fn keeps_default_actions(&self) -> bool {
        self.header.is_keep()
            && self.actions.is_keep()
            && !matches!(self.content, SlotOverride::Hide | SlotOverride::Replace(_))
    }

    /// 将 `header`/`actions`/`summary`/`sidebar`/`footer` 应用到 `ResourcePage`。
    pub(crate) fn apply_to_page(&self, mut page: ResourcePage) -> ResourcePage {
        page = match &self.header {
            SlotOverride::Keep => page,
            SlotOverride::Hide => page.without_header(),
            SlotOverride::Replace(slot)
            | SlotOverride::Before(slot)
            | SlotOverride::After(slot) => page.header_slot(slot.clone()),
            SlotOverride::Wrap(wrap) => page.header_slot(wrap(SchemaSlot::empty())),
        };
        page = match &self.actions {
            SlotOverride::Keep => page,
            SlotOverride::Hide => page.clear_actions(),
            SlotOverride::Replace(slot) => page.replace_actions(slot.clone()),
            SlotOverride::Before(slot) => page.prepend_actions(slot.clone()),
            SlotOverride::After(slot) => page.action(slot.clone()),
            SlotOverride::Wrap(wrap) => page.replace_actions(wrap(SchemaSlot::empty())),
        };
        if let SlotOverride::Replace(slot)
        | SlotOverride::Before(slot)
        | SlotOverride::After(slot) = &self.summary
        {
            page = page.summary(slot.clone());
        }
        if let SlotOverride::Replace(slot)
        | SlotOverride::Before(slot)
        | SlotOverride::After(slot) = &self.sidebar
        {
            page = match self.sidebar_placement {
                SidebarPlacement::End => page.sidebar(slot.clone()),
                SidebarPlacement::Start => page.sidebar_start(slot.clone()),
            };
        }
        if let SlotOverride::Replace(slot)
        | SlotOverride::Before(slot)
        | SlotOverride::After(slot) = &self.footer
        {
            page = page.footer(slot.clone());
        }
        page
    }

    /// 渲染主内容槽位：按 `SlotOverride` 决定保留、替换、前后追加或包裹默认正文。
    pub(crate) fn render_content(
        &self,
        ctx: &RenderCtx<'_>,
        default_content: impl FnOnce(&mut RenderSink<'_>),
        sink: &mut RenderSink<'_>,
    ) {
        let ctx = crate::sdui::resource::closure_ctx(ctx).with_render_ctx(ctx);
        self.render_content_in(&ctx, default_content, sink);
    }

    /// 同 `render_content`，槽位内容按 `ctx` 求值。
    pub(crate) fn render_content_in(
        &self,
        ctx: &ClosureCtx<'_>,
        default_content: impl FnOnce(&mut RenderSink<'_>),
        sink: &mut RenderSink<'_>,
    ) {
        match &self.content {
            SlotOverride::Keep => default_content(sink),
            SlotOverride::Hide => {}
            SlotOverride::Replace(slot) => slot.render(ctx, sink),
            SlotOverride::Before(slot) => {
                slot.render(ctx, sink);
                default_content(sink);
            }
            SlotOverride::After(slot) => {
                default_content(sink);
                slot.render(ctx, sink);
            }
            SlotOverride::Wrap(wrap) => {
                let (html, assets) = render_with_assets(default_content);
                let inner = SchemaSlot::view(crate::sdui::Lazy(move |s: &mut RenderSink<'_>| {
                    if !html.is_empty() {
                        s.buf.push_raw(&html);
                    }
                    s.assets.extend_assets(&assets);
                }));
                wrap(inner).render(ctx, sink);
            }
        }
    }

    /// 收集各个槽位中嵌入的 `OperationAction`/`ResourceAction`，自动登记到宿主页面的 `ActionState`。
    pub(crate) fn collect_actions(&self) -> Vec<ResourceAction> {
        let mut collected = Vec::new();
        for slot in [
            &self.header,
            &self.actions,
            &self.summary,
            &self.content,
            &self.sidebar,
            &self.footer,
        ] {
            if let Some(schema) = slot.as_schema() {
                collected.extend(super::actions::collect_schema_actions(&schema));
            }
        }
        collected
    }
}

/// 构造一次干跑 `PageSlotCtx` 用于在初始化阶段收集槽位内嵌动作。
pub(crate) fn probe_slot_actions(
    build: impl FnOnce(&PageSlotCtx<'_>) -> PageSlots,
) -> Vec<ResourceAction> {
    let viewer = Viewer::anonymous();
    let render = RenderCtx::new("slot-probe", 0);
    let ctx = PageSlotCtx {
        render,
        viewer: &viewer,
        record: None,
        access: ResourceAccess::all(),
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        build(&ctx).collect_actions()
    }))
    .unwrap_or_default()
}

/// 合并 `ResourceContract` 级与页面实例级槽位配置。
pub(crate) fn resolve_page_slots(
    render: RenderCtx<'_>,
    record: Option<&Value>,
    access: ResourceAccess,
    contract_slots: impl FnOnce(&PageSlotCtx<'_>) -> PageSlots,
    instance_slots: Option<&PageSlotsFn>,
) -> PageSlots {
    let fallback = Viewer::anonymous();
    let viewer = render.viewer().unwrap_or(&fallback);
    let ctx = PageSlotCtx {
        render,
        viewer,
        record,
        access,
    };
    let base = contract_slots(&ctx);
    match instance_slots {
        Some(extra) => base.merge(extra(&ctx)),
        None => base,
    }
}
