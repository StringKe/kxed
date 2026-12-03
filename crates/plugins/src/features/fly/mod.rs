//! Fly 功能开关管理页：列出已声明开关，按全局或范围强制开启、关闭或恢复默认放量；写入操作绑定当前 viewer 为审计操作者，联动 `FeaturesPlugin::with_audit_log()`。
//! 只对 `Operators` 登记的运维开放，判定与 `SettingsPage` 相同：当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。

mod render;
#[cfg(test)]
mod tests;

use crate::features::{AppCtxFeatures, FeatureSummary, FeaturesError, MAX_SCOPE_BYTES};
use kxed_core::audit::within_actor;
use kxed_core::AppCtx;
use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    ComponentEvent, ComponentFuture, ComponentOperation, Dehydrator, EventCtx, FormState, Html,
    Language, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, ResourcePage, Style,
    Validator, Viewer,
};
use kxed_livecell::fly::ResourceError;
use render::{messages, parse_bool, text, viewer_actor};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;

pub(super) const GLOBAL_ENABLE: &str = "$features.global.enable";
pub(super) const GLOBAL_DISABLE: &str = "$features.global.disable";
pub(super) const GLOBAL_RESET: &str = "$features.global.reset";
pub(super) const SCOPE_SAVE: &str = "$features.scope.save";
pub(super) const SCOPE_RESET: &str = "$features.scope.reset";
const OPERATORS_ONLY: &str = "features-operators-only";

type RoleOf = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Option<String>, ResourceError>> + Send + Sync,
>;

struct Shared {
    app: AppCtx,
    operators: Operators,
    role_of: RoleOf,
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
    shared: Arc<Shared>,
    items: Vec<FeatureSummary>,
    form: FormState,
    error: Option<String>,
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
        })))
    }

    fn fresh(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            items: Vec::new(),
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

    async fn load(&mut self) -> Result<(), LiveError> {
        let features = self.shared.app.features().map_err(LiveError::unavailable)?;
        self.items = features.list().await.map_err(LiveError::unavailable)?;
        let default_feature = self
            .items
            .first()
            .map(|item| item.name.clone())
            .unwrap_or_default();
        self.form.fill(json!({
            "feature": default_feature,
            "scope": "",
            "active": true,
        }));
        Ok(())
    }

    async fn mutate_global(&mut self, ctx: &mut EventCtx<'_>, feature: &str, action: GlobalAction) {
        self.error = None;
        let Ok(features) = self.shared.app.features() else {
            self.error = Some(text(&ctx, "features-save-failed"));
            return;
        };
        let actor = viewer_actor(ctx.viewer());
        let outcome = within_actor(actor, async {
            match action {
                GlobalAction::Enable => features.enable(feature, None).await.map(|()| false),
                GlobalAction::Disable => features.disable(feature, None).await.map(|()| false),
                GlobalAction::Reset => features.reset(feature, None).await,
            }
        })
        .await;
        self.finish_mutation(ctx, feature, matches!(action, GlobalAction::Reset), outcome)
            .await;
    }

    async fn save_scope(&mut self, ctx: &mut EventCtx<'_>) {
        self.error = None;
        let schema = render::scope_form_schema(&ctx, &self.items);
        let validator = Validator::from_schema(schema.clone());
        let Some(submitted) = self
            .form
            .submit(&validator, &Dehydrator::from_schema(schema), ctx)
        else {
            return;
        };
        let feature = submitted
            .get("feature")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        if !self.items.iter().any(|item| item.name == feature) {
            ctx.add_error("feature", text(&ctx, "features-invalid-feature"));
            return;
        }
        let scope = submitted
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        if scope.is_empty() || scope.len() > MAX_SCOPE_BYTES {
            let msg = messages().text_with(
                &ctx,
                "features-invalid-scope",
                &[("max", (MAX_SCOPE_BYTES as i64).into())],
            );
            ctx.add_error("scope", msg);
            return;
        }
        let active = parse_bool(submitted.get("active"));
        let Ok(features) = self.shared.app.features() else {
            self.error = Some(text(&ctx, "features-save-failed"));
            return;
        };
        let actor = viewer_actor(ctx.viewer());
        let outcome = within_actor(actor, async {
            if active {
                features
                    .enable(&feature, Some(&scope))
                    .await
                    .map(|()| false)
            } else {
                features
                    .disable(&feature, Some(&scope))
                    .await
                    .map(|()| false)
            }
        })
        .await;
        self.finish_mutation(ctx, &feature, false, outcome).await;
    }

    async fn reset_scope(&mut self, ctx: &mut EventCtx<'_>, feature: &str, scope: &str) {
        self.error = None;
        let Ok(features) = self.shared.app.features() else {
            self.error = Some(text(&ctx, "features-save-failed"));
            return;
        };
        let actor = viewer_actor(ctx.viewer());
        let outcome = within_actor(actor, features.reset(feature, Some(scope))).await;
        self.finish_mutation(ctx, feature, true, outcome).await;
    }

    async fn finish_mutation(
        &mut self,
        ctx: &mut EventCtx<'_>,
        feature: &str,
        reset: bool,
        outcome: Result<bool, FeaturesError>,
    ) {
        match outcome {
            Ok(_) => {
                if let Err(error) = self.load().await {
                    self.error = Some(error.to_string());
                    return;
                }
                let key = if reset {
                    "features-reset-done"
                } else {
                    "features-updated"
                };
                let notice = messages().text_with(&ctx, key, &[("feature", feature.into())]);
                ctx.notify("success", notice);
            }
            Err(_) => self.error = Some(text(&ctx, "features-save-failed")),
        }
    }
}

#[derive(Clone, Copy)]
enum GlobalAction {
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
                self.save_scope(ctx).await;
                Ok(())
            }
            SCOPE_RESET => {
                self.reset_scope(ctx, arg(0), arg(1)).await;
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        render::render_page(&ctx, &self.items, self.error.as_deref())
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
