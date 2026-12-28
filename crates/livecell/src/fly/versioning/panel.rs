//! `VersionHistoryPanel` 交互面板核心状态机与 `LiveComponent` 实现：支持嵌入资源详情页 Tab、独立版本页或侧边 Drawer，在挂载与每次敏感操作前均向 `VersionHistorySource` 实时校验权限。

use super::contract::{VersionDiffPayload, VersionId, VersionSnapshot, VersionSummary};
use super::panel_events::handle_panel_event;
use super::panel_render::render_panel;
use super::source::{VersionActionPermission, VersionHistorySource};
use crate::fly::ResourceError;
use crate::sdui::versioning::DiffViewMode;
use crate::sdui::{
    ComponentEvent, EventCtx, Language, LiveComponent, LiveResult, MountCtx, RenderCtx, RenderSsr,
    ResourcePage, Style,
};

pub const ACTION_VERSION_PREVIEW: &str = "$versioning.preview";
pub const ACTION_VERSION_RETURN_CURRENT: &str = "$versioning.return_current";
pub const ACTION_VERSION_COMPARE_CURRENT: &str = "$versioning.compare_current";
pub const ACTION_VERSION_SELECT_COMPARE: &str = "$versioning.select_compare";
pub const ACTION_VERSION_SWAP_COMPARE: &str = "$versioning.swap_compare";
pub const ACTION_VERSION_TOGGLE_ONLY_CHANGES: &str = "$versioning.toggle_only_changes";
pub const ACTION_VERSION_SET_DIFF_MODE: &str = "$versioning.set_diff_mode";
pub const ACTION_VERSION_LOAD_MORE: &str = "$versioning.load_more";
pub const ACTION_VERSION_OPEN_ROLLBACK: &str = "$versioning.open_rollback";
pub const ACTION_VERSION_CANCEL_ROLLBACK: &str = "$versioning.cancel_rollback";
pub const ACTION_VERSION_CONFIRM_ROLLBACK: &str = "$versioning.confirm_rollback";
pub const ACTION_VERSION_PUBLISH: &str = "$versioning.publish";
pub const ACTION_VERSION_REFRESH: &str = "$versioning.refresh";

const DEFAULT_PAGE_SIZE: usize = 20;

/// 面板的呈现宿主模式：嵌入详情页 Tab、独立页面或侧边 Drawer。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VersionPanelMode {
    #[default]
    Embedded,
    Page,
    Drawer {
        key: String,
    },
}

/// 面板主内容区当前的视图状态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VersionPanelView {
    #[default]
    Timeline,
    Preview(VersionId),
    Compare {
        base: VersionId,
        target: VersionId,
    },
}

/// 二次危险回滚确认弹窗状态，携带影响预览差异、乐观锁冲突态与变更原因输入。
#[derive(Clone, Debug)]
pub struct RollbackConfirmState {
    pub target: VersionSummary,
    pub expected_version: VersionId,
    pub impact_diff: Option<VersionDiffPayload>,
    pub reason: String,
    pub error: Option<String>,
    pub conflict: bool,
}

/// Fly 资源级版本管理完整交互面板。
pub struct VersionHistoryPanel<S: VersionHistorySource> {
    pub(super) source: S,
    pub(super) resource_id: String,
    pub(super) resource_label: Option<String>,
    pub(super) mode: VersionPanelMode,
    pub(super) field_prefix: String,
    pub(super) page_size: usize,
    pub(super) require_rollback_reason: bool,
    pub(super) permissions: VersionActionPermission,
    pub(super) versions: Vec<VersionSummary>,
    pub(super) next_cursor: Option<String>,
    pub(super) current_version: Option<VersionId>,
    pub(super) view: VersionPanelView,
    pub(super) preview_snapshot: Option<VersionSnapshot>,
    pub(super) compare_diff: Option<VersionDiffPayload>,
    pub(super) compare_selection: Vec<VersionId>,
    pub(super) only_changes: bool,
    pub(super) diff_mode: DiffViewMode,
    pub(super) rollback_confirm: Option<RollbackConfirmState>,
    pub(super) error: Option<ResourceError>,
    pub(super) language: Language,
}

impl<S: VersionHistorySource> VersionHistoryPanel<S> {
    pub fn new(source: S, resource_id: impl Into<String>) -> Self {
        Self {
            source,
            resource_id: resource_id.into(),
            resource_label: None,
            mode: VersionPanelMode::Embedded,
            field_prefix: "$versioning".to_owned(),
            page_size: DEFAULT_PAGE_SIZE,
            require_rollback_reason: false,
            permissions: VersionActionPermission::none(),
            versions: Vec::new(),
            next_cursor: None,
            current_version: None,
            view: VersionPanelView::Timeline,
            preview_snapshot: None,
            compare_diff: None,
            compare_selection: Vec::new(),
            only_changes: false,
            diff_mode: DiffViewMode::Unified,
            rollback_confirm: None,
            error: None,
            language: Language::default(),
        }
    }

    pub fn resource_label(mut self, label: impl Into<String>) -> Self {
        self.resource_label = Some(label.into());
        self
    }

    pub fn mode(mut self, mode: VersionPanelMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn page_mode(mut self) -> Self {
        self.mode = VersionPanelMode::Page;
        self
    }

    pub fn in_drawer(mut self, key: impl Into<String>) -> Self {
        self.mode = VersionPanelMode::Drawer { key: key.into() };
        self
    }

    pub fn field_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.field_prefix = prefix.into();
        self
    }

    pub fn page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// 要求执行回滚前必须填写变更原因。
    pub fn require_rollback_reason(mut self) -> Self {
        self.require_rollback_reason = true;
        self
    }

    pub fn without_require_rollback_reason(mut self) -> Self {
        self.require_rollback_reason = false;
        self
    }

    pub fn permissions(&self) -> VersionActionPermission {
        self.permissions
    }

    pub fn versions(&self) -> &[VersionSummary] {
        &self.versions
    }

    pub fn current_version(&self) -> Option<&VersionId> {
        self.current_version.as_ref()
    }

    pub fn active_view(&self) -> &VersionPanelView {
        &self.view
    }

    pub fn is_only_changes(&self) -> bool {
        self.only_changes
    }

    pub fn diff_mode(&self) -> DiffViewMode {
        self.diff_mode
    }

    pub fn rollback_confirm(&self) -> Option<&RollbackConfirmState> {
        self.rollback_confirm.as_ref()
    }

    pub(super) fn base_field(&self) -> String {
        format!("{}.base", self.field_prefix)
    }

    pub(super) fn target_field(&self) -> String {
        format!("{}.target", self.field_prefix)
    }

    pub(super) fn rollback_reason_field(&self) -> String {
        format!("{}.rollback_reason", self.field_prefix)
    }

    /// 在宿主页面的 `mount` 中初始化版本面板（也由 `LiveComponent::mount` 直接调用）。
    pub async fn mount_panel(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        self.reload_list(ctx.viewer()).await;
        Ok(())
    }

    /// 在宿主页面的 `event` 中分发版本面板事件；返回 `Ok(true)` 表示已由版本面板消费。
    pub async fn dispatch_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        handle_panel_event(self, event, ctx).await
    }

    /// 同步渲染版本管理面板，供嵌入详情页 Tab、自定义页或抽屉直接组合。
    pub fn render_panel<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        render_panel(self, ctx)
    }

    /// 失去查看权限后清空已缓存的版本列表、快照、对比与回滚确认状态，避免敏感视图继续留在渲染树中。
    pub(super) fn clear_cached_views(&mut self) {
        self.versions.clear();
        self.next_cursor = None;
        self.preview_snapshot = None;
        self.compare_diff = None;
        self.compare_selection.clear();
        self.rollback_confirm = None;
        self.view = VersionPanelView::Timeline;
    }

    pub(super) async fn reload_list(&mut self, viewer: &crate::sdui::Viewer) {
        let perms = match self.source.permissions(viewer, &self.resource_id).await {
            Ok(perms) => perms,
            Err(err) => {
                self.permissions = VersionActionPermission::none();
                self.error = Some(err);
                return;
            }
        };
        self.permissions = perms;
        if !perms.can_view() {
            self.clear_cached_views();
            self.error = Some(ResourceError::operation(
                crate::fly::ResourceErrorKind::Denied,
            ));
            return;
        }
        match self
            .source
            .list_versions(viewer, &self.resource_id, None, self.page_size)
            .await
        {
            Ok(page) => {
                self.versions = page.items;
                self.next_cursor = page.next_cursor;
                self.current_version = page
                    .current_version
                    .or_else(|| self.versions.first().map(|v| v.id.clone()));
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }
}

impl<S: VersionHistorySource> LiveComponent for VersionHistoryPanel<S> {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.mount_panel(ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.dispatch_event(&event, ctx).await? {
            return Ok(());
        }
        Err(crate::sdui::LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.render_panel(ctx)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
