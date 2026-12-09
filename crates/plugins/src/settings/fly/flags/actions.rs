//! 功能开关管理页的写入事件处理：全局强制开启/关闭/恢复默认，以及范围覆写保存与清除，全部绑定当前 viewer 审计操作者。

use super::render::{messages, parse_bool, text, viewer_actor};
use super::scopes::{scope_form_schema, ScopeInput};
use super::{FeaturesPage, GlobalAction};
use crate::settings::{AppCtxFeatures, FeatureScopeConfig, FeaturesError, MAX_SCOPE_BYTES};
use kxed_core::audit::within_actor;
use kxed_livecell::fly::sdui::{Dehydrator, EventCtx, Validator};
use serde_json::Value;

impl FeaturesPage {
    pub(super) async fn mutate_global(
        &mut self,
        ctx: &mut EventCtx<'_>,
        feature: &str,
        action: GlobalAction,
    ) {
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

    pub(super) async fn save_scope(&mut self, ctx: &mut EventCtx<'_>, feature_arg: Option<&str>) {
        self.error = None;
        let feature = feature_arg
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or(self.expanded.as_deref())
            .unwrap_or("")
            .to_owned();
        if !self.items.iter().any(|item| item.name == feature) {
            ctx.add_error("feature", text(&ctx, "features-invalid-feature"));
            return;
        }
        let Some(config) = self.scope_config(&feature).cloned() else {
            ctx.add_error("feature", text(&ctx, "features-scope-unsupported"));
            return;
        };
        if matches!(config, FeatureScopeConfig::Loader(_)) {
            self.ensure_scope_options(&feature).await;
        }
        let Some(input) = self.scope_input(&feature) else {
            ctx.add_error("feature", text(&ctx, "features-scope-unsupported"));
            return;
        };
        let schema = scope_form_schema(&ctx, input);
        let validator = Validator::from_schema(schema.clone());
        let Some(submitted) = self
            .form
            .submit(&validator, &Dehydrator::from_schema(schema), ctx)
        else {
            return;
        };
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
        if let Some(ScopeInput::Select(options)) = self.scope_input(&feature) {
            if !options.iter().any(|opt| opt.value == scope) {
                ctx.add_error("scope", text(&ctx, "features-invalid-scope-option"));
                return;
            }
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
        if outcome.is_ok() {
            self.expanded = Some(feature.clone());
        }
        self.finish_mutation(ctx, &feature, false, outcome).await;
    }

    pub(super) async fn reset_scope(&mut self, ctx: &mut EventCtx<'_>, feature: &str, scope: &str) {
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
