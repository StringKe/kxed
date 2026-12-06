//! Fly 功能开关管理页：列出已声明开关，按全局或范围强制开启、关闭或恢复默认放量；写入操作绑定当前 viewer 为审计操作者，联动 `FeaturesPlugin::with_audit_log()`。
//! 只对 `Operators` 登记的运维开放，判定与 `SettingsPage` 相同：当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。

mod actions;
mod render;
mod scopes;
#[cfg(test)]
mod tests;

use crate::features::{AppCtxFeatures, FeatureMeta, FeatureSummary};
use kxed_core::AppCtx;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    ComponentEvent, ComponentFuture, ComponentOperation, EventCtx, FormState, Html, Language,
    LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, ResourcePage, Style, Viewer,
};
use kxed_livecell::fly::ResourceError;
use render::text;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub(super) const GLOBAL_ENABLE: &str = "$features.global.enable";
pub(super) const GLOBAL_DISABLE: &str = "$features.global.disable";
pub(super) const GLOBAL_RESET: &str = "$features.global.reset";
pub(super) const SCOPE_SAVE: &str = "$features.scope.save";
pub(super) const SCOPE_RESET: &str = "$features.scope.reset";
pub(super) const SCOPE_TOGGLE: &str = "$features.scope.toggle";
const OPERATORS_ONLY: &str = "features-operators-only";

type RoleOf = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Option<String>, ResourceError>> + Send + Sync,
>;

#[derive(Clone)]
pub(super) struct Shared {
    pub(super) app: AppCtx,
    operators: Operators,
    role_of: RoleOf,
    metas: HashMap<String, FeatureMeta>,
}

impl Shared {
    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        let operators = &self.operators;
        if viewer.tenant() != Some(operators.tenant.as_str()) || viewer.subject().is_none() {
            return Ok(false);
        }
        let role = (self.role_of)(viewer.clone()).await?;
        Ok(role.is_some_and(|role| operators.roles.contains(&role)))
    }
}

/// 功能开关管理页，用 `Panel::authorized_page(path, "Features", move || page.clone(), move |viewer| gate.allows(viewer))` 注册，`gate` 是同一页的克隆；克隆得到的是一张没有状态的新页。
pub struct FeaturesPage {
    pub(super) shared: Arc<Shared>,
    pub(super) items: Vec<FeatureSummary>,
    pub(super) expanded: Option<String>,
    pub(super) form: FormState,
    pub(super) error: Option<String>,
    language: Language,
}

impl FeaturesPage {
    /// `app` 是应用的 `AppCtx`；`operators` 的 `roles` 为空或名字不合账户名规则时返回 [`OperatorsError`]，`role_of` 给出 viewer 在当前租户里的角色，与 `SettingsPage::new` 相同。
    pub fn new<F, Fut>(
        app: AppCtx,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        operators.check(&[])?;
        let role_of: RoleOf = Arc::new(move |viewer| Box::pin(role_of(viewer)));
        Ok(Self::fresh(Arc::new(Shared {
            app,
            operators,
            role_of,
            metas: HashMap::new(),
        })))
    }

    /// 为指定开关 key 注册页面展示元数据（业务名称与用途说明）；优先级高于 `FeaturesPlugin::with_feature_meta`。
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
            expanded: None,
            form: FormState::new(),
            error: None,
            language: Language::default(),
        }
    }

    /// 交给 `Panel::authorized_page` 的导航判定：只对运维显示条目，角色读不出时是 `Err`。
    pub fn allows(
        &self,
        viewer: Viewer,
    ) -> impl Future<Output = Result<bool, String>> + Send + 'static {
        let shared = self.shared.clone();
        async move {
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
        if let Some(current) = &self.expanded {
            if !self.items.iter().any(|item| item.name == *current) {
                self.expanded = None;
            }
        }
        let default_feature = self
            .expanded
            .clone()
            .or_else(|| self.items.first().map(|item| item.name.clone()))
            .unwrap_or_default();
        self.reset_scope_form(&default_feature);
        Ok(())
    }

    fn reset_scope_form(&mut self, feature: &str) {
        self.form.fill(json!({
            "feature": feature,
            "scope": "",
            "active": true,
        }));
    }

    fn toggle_scope_panel(&mut self, feature: &str) {
        if self.expanded.as_deref() == Some(feature) {
            self.expanded = None;
        } else if self.items.iter().any(|item| item.name == feature) {
            self.expanded = Some(feature.to_owned());
            self.reset_scope_form(feature);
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
        if self.form.apply(&event) {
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
                self.toggle_scope_panel(arg(0));
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        render::render_page(
            &ctx,
            &self.items,
            &self.shared.metas,
            self.expanded.as_deref(),
            self.error.as_deref(),
        )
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
