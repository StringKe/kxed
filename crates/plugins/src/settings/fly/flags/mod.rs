//! Fly 功能开关管理页：列出已声明开关，按全局或范围强制开启、关闭或恢复默认放量；写入操作绑定当前 viewer 为审计操作者，联动 `SettingsPlugin::with_audit_log()`。
//! 准入权限统一交由 `core::auth::Authorizer`（默认动作 [`DEFAULT_FEATURES_ACTION`]）判定。

mod actions;
mod render;
mod row;
mod scopes;
#[cfg(test)]
mod tests;

use crate::settings::{
    AppCtxFeatures, FeatureMeta, FeatureScopeConfig, FeatureSummary, ScopeOption,
};
use kxed_core::AppCtx;
use kxed_livecell::fly::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FormState, Language, LiveComponent, LiveError,
    LiveResult, MountCtx, RenderCtx, RenderSsr, ResourcePage, Style, Viewer,
};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use render::text;
use scopes::ScopeInput;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

/// 功能开关管理页默认授权动作 ID。
pub const DEFAULT_FEATURES_ACTION: &str = "Features::Action::\"ManageFeatures\"";

pub(super) const GLOBAL_ENABLE: &str = "$features.global.enable";
pub(super) const GLOBAL_DISABLE: &str = "$features.global.disable";
pub(super) const GLOBAL_RESET: &str = "$features.global.reset";
pub(super) const SCOPE_SAVE: &str = "$features.scope.save";
pub(super) const SCOPE_RESET: &str = "$features.scope.reset";
pub(super) const SCOPE_TOGGLE: &str = "$features.scope.toggle";
const OPERATORS_ONLY: &str = "features-operators-only";

#[derive(Clone)]
pub(super) struct Shared {
    pub(super) app: AppCtx,
    action: String,
    metas: HashMap<String, FeatureMeta>,
    hide_when_empty: bool,
}

impl Shared {
    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        viewer
            .can_action(&self.action)
            .await
            .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))
    }
}

/// 功能开关管理页，用 `Panel::authorized_page(path, "Features", move || page.clone(), move |viewer| gate.allows(viewer))` 注册，`gate` 是同一页的克隆；克隆得到的是一张没有状态的新页。
pub struct FeaturesPage {
    pub(super) shared: Arc<Shared>,
    pub(super) items: Vec<FeatureSummary>,
    pub(super) declared_scopes: HashMap<String, FeatureScopeConfig>,
    pub(super) loaded_scope_options: HashMap<String, Vec<ScopeOption>>,
    pub(super) scope_load_errors: HashMap<String, String>,
    pub(super) expanded: Option<String>,
    pub(super) form: FormState,
    pub(super) error: Option<String>,
    language: Language,
}

impl FeaturesPage {
    /// 用应用上下文创建功能开关页。[`Authorizer`](kxed_core::auth::Authorizer) 默认检查 `Features::Action::"ManageFeatures"`，可用 [`Self::with_action`] 修改。
    pub fn new(app: AppCtx) -> Self {
        Self::fresh(Arc::new(Shared {
            app,
            action: DEFAULT_FEATURES_ACTION.to_owned(),
            metas: HashMap::new(),
            hide_when_empty: true,
        }))
    }

    /// 没有已声明功能开关时是否在侧栏自动隐藏入口（默认 `true`）；直访 URL 仍可展示空态页。
    #[must_use]
    pub fn hide_when_empty(mut self, hide: bool) -> Self {
        Arc::make_mut(&mut self.shared).hide_when_empty = hide;
        self
    }

    /// 覆盖运维准入动作 ID。
    #[must_use]
    pub fn with_action(mut self, action: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.shared).action = action.into();
        self
    }

    /// 为指定开关 key 注册页面展示元数据（业务名称与用途说明）；优先级高于 `SettingsPlugin::with_feature_meta`。
    #[must_use]
    pub fn with_meta(mut self, name: impl Into<String>, meta: FeatureMeta) -> Self {
        Arc::make_mut(&mut self.shared)
            .metas
            .insert(name.into(), meta);
        self
    }

    /// 批量注册开关页面展示元数据。
    #[must_use]
    pub fn with_metas<I, K>(mut self, metas: I) -> Self
    where
        I: IntoIterator<Item = (K, FeatureMeta)>,
        K: Into<String>,
    {
        let map = &mut Arc::make_mut(&mut self.shared).metas;
        for (name, meta) in metas {
            map.insert(name.into(), meta);
        }
        self
    }

    fn fresh(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            items: Vec::new(),
            declared_scopes: HashMap::new(),
            loaded_scope_options: HashMap::new(),
            scope_load_errors: HashMap::new(),
            expanded: None,
            form: FormState::new(),
            error: None,
            language: Language::default(),
        }
    }

    fn scope_config(&self, feature: &str) -> Option<&FeatureScopeConfig> {
        self.shared
            .metas
            .get(feature)
            .and_then(|meta| meta.scope.as_ref())
            .or_else(|| self.declared_scopes.get(feature))
    }

    fn scope_input(&self, feature: &str) -> Option<ScopeInput<'_>> {
        match self.scope_config(feature)? {
            FeatureScopeConfig::Options(options) => Some(ScopeInput::Select(options.as_slice())),
            FeatureScopeConfig::Loader(_) => {
                let options = self
                    .loaded_scope_options
                    .get(feature)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                Some(ScopeInput::Select(options))
            }
            FeatureScopeConfig::CustomInput => Some(ScopeInput::CustomInput),
        }
    }

    async fn load_scope_options(&mut self, feature: &str) {
        let Some(FeatureScopeConfig::Loader(loader)) = self.scope_config(feature).cloned() else {
            return;
        };
        match loader.load().await {
            Ok(options) => {
                let normalized = options
                    .into_iter()
                    .map(|opt| ScopeOption::new(opt.value, opt.label))
                    .filter(|opt| !opt.value.is_empty())
                    .collect();
                self.loaded_scope_options
                    .insert(feature.to_owned(), normalized);
                self.scope_load_errors.remove(feature);
            }
            Err(error) => {
                tracing::warn!(%error, feature, "failed to load feature scope options");
                self.scope_load_errors.insert(feature.to_owned(), error);
            }
        }
    }

    async fn ensure_scope_options(&mut self, feature: &str) {
        if !self.loaded_scope_options.contains_key(feature) {
            self.load_scope_options(feature).await;
        }
    }

    /// 交给 `Panel::authorized_page` 的导航判定：只对运维显示条目，无已声明开关且启用 `hide_when_empty` 时自动隐藏，角色读不出时是 `Err`。
    pub fn allows(
        &self,
        viewer: Viewer,
    ) -> impl Future<Output = Result<bool, String>> + Send + 'static {
        let shared = self.shared.clone();
        async move {
            if shared.hide_when_empty
                && shared
                    .app
                    .features()
                    .is_ok_and(|features| features.is_empty())
            {
                return Ok(false);
            }
            shared
                .is_operator(&viewer)
                .await
                .map_err(|_| "the operator role could not be read".to_owned())
        }
    }

    async fn allowed(&self, viewer: &Viewer) -> Result<bool, LiveError> {
        self.shared
            .is_operator(viewer)
            .await
            .map_err(|_| LiveError::unavailable(text(&self.language, "features-role-unavailable")))
    }

    pub(super) async fn load(&mut self) -> Result<(), LiveError> {
        let features = self.shared.app.features().map_err(LiveError::unavailable)?;
        self.items = features.list().await.map_err(LiveError::unavailable)?;
        self.declared_scopes.clear();
        for item in &self.items {
            if let Some(scope) = features
                .meta(&item.name)
                .and_then(|meta| meta.scope.clone())
            {
                self.declared_scopes.insert(item.name.clone(), scope);
            }
        }
        if let Some(current) = &self.expanded {
            if !self.items.iter().any(|item| item.name == *current)
                || self.scope_config(current).is_none()
            {
                self.expanded = None;
            }
        }
        if let Some(expanded) = self.expanded.clone() {
            self.ensure_scope_options(&expanded).await;
        }
        self.reset_scope_form();
        Ok(())
    }

    fn reset_scope_form(&mut self) {
        self.form.fill(json!({
            "scope": "",
            "active": true,
        }));
    }

    async fn toggle_scope_panel(&mut self, feature: &str) {
        if self.expanded.as_deref() == Some(feature) {
            self.expanded = None;
        } else if self.items.iter().any(|item| item.name == feature)
            && self.scope_config(feature).is_some()
        {
            self.expanded = Some(feature.to_owned());
            self.reset_scope_form();
            self.load_scope_options(feature).await;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum GlobalAction {
    Enable,
    Disable,
    Reset,
}

impl Clone for FeaturesPage {
    fn clone(&self) -> Self {
        Self::fresh(self.shared.clone())
    }
}

impl LiveComponent for FeaturesPage {
    fn title(&self) -> Option<String> {
        Some(text(&self.language, "features-title"))
    }

    fn heading(&self) -> Option<String> {
        Some(text(&self.language, "features-title"))
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        if !self.allowed(ctx.viewer()).await? {
            return Err(LiveError::forbidden(text(&ctx, OPERATORS_ONLY)));
        }
        self.load().await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.allowed(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => return Err(LiveError::forbidden(text(&ctx, OPERATORS_ONLY))),
            Err(_) => {
                self.error = Some(text(&ctx, "features-save-failed"));
                return Ok(());
            }
        }
        if self.form.apply(&event, ctx.fields()) {
            return Ok(());
        }
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(());
        };
        let arg = |index: usize| params.get(index).and_then(Value::as_str).unwrap_or("");
        match event.target.as_str() {
            GLOBAL_ENABLE => {
                self.mutate_global(ctx, arg(0), GlobalAction::Enable).await;
                Ok(())
            }
            GLOBAL_DISABLE => {
                self.mutate_global(ctx, arg(0), GlobalAction::Disable).await;
                Ok(())
            }
            GLOBAL_RESET => {
                self.mutate_global(ctx, arg(0), GlobalAction::Reset).await;
                Ok(())
            }
            SCOPE_SAVE => {
                let feature_arg = params.first().and_then(Value::as_str);
                self.save_scope(ctx, feature_arg).await;
                Ok(())
            }
            SCOPE_RESET => {
                self.reset_scope(ctx, arg(0), arg(1)).await;
                Ok(())
            }
            SCOPE_TOGGLE => {
                self.toggle_scope_panel(arg(0)).await;
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        render::render_page(ctx, self)
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = ResourcePage::styles();
        styles.push(render::page_style());
        styles
    }
}
