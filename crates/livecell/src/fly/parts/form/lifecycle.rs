//! `FlyForm` 的异步装载、提交校验、乐观锁写入与回读刷新生命周期。

use super::FlyForm;
use super::version::{preserved_cursors, preserved_other_scopes};
use crate::fly::ResourceError;
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::form_write_error_scoped;
use crate::sdui::{Dehydrator, EventCtx, MountCtx, PageLanguage, Schema, Validator, Viewer};
use serde_json::Value;
use std::future::Future;

/// 提交前置校验未通过的原因，便于宿主按需上报审计或分支处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyFormSubmitRejection {
    RefreshPending,
    VersionConflict,
    Validation,
}

/// 一步保存流程（`save_and_reload` / `submit_with`）的最终结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyFormOutcome {
    /// 持久化与回读均成功。
    Saved,
    /// 持久化成功，但回读失败，表单已切入受保护只读刷新态。
    SavedReloadFailed,
    /// 命中保存前条件确认，弹窗已挂起，尚未落库。
    PendingConfirm,
    /// 持久化或前置校验未通过，字段错与表单错已回显。
    Failed,
}

impl FlyForm {
    /// 装载初始值、预加载 `Select::options_async` 选项与远程选项的第一页，并绑定乐观锁重挂恢复校验。
    pub async fn load(
        &mut self,
        ctx: &mut MountCtx<'_>,
        schema: &Schema,
        initial: Value,
    ) -> Result<(), ResourceError> {
        let dehydrator = Dehydrator::from_schema(schema.clone());
        self.load_with(ctx, schema, &dehydrator, initial).await
    }

    /// 使用显式 `Dehydrator` 装载初始值、预加载异步选项并绑定乐观锁重挂恢复校验。
    pub async fn load_with(
        &mut self,
        ctx: &mut MountCtx<'_>,
        schema: &Schema,
        dehydrator: &Dehydrator,
        initial: Value,
    ) -> Result<(), ResourceError> {
        let lang = ctx.language();
        let viewer = ctx.viewer().clone();
        let options = crate::sdui::fields::select::async_options::load_schema_options_with_state(
            schema,
            &viewer,
            &lang,
            &initial,
            ctx.procedures().ok(),
        )
        .await?;
        self.form.set_async_options(options);
        self.fill(initial);
        self.version.bind(
            ctx,
            self.version_field.as_deref(),
            schema,
            dehydrator,
            &self.record,
            self.scope.as_deref(),
        );
        if self.version.requires_reload() {
            self.form_error = Some(ResourceError::version_conflict().localized_message(&*ctx));
        }
        Ok(())
    }

    /// 独立预加载 `Select::options_async`，便于宿主在 `tokio::join!` 中与其他异步加载并行。此时还没有表单取值，远程选项的第一页由 `load` 取。
    pub async fn load_async_options(
        &mut self,
        schema: &Schema,
        viewer: &Viewer,
        page: &impl PageLanguage,
    ) -> Result<(), ResourceError> {
        let options = crate::sdui::fields::select::async_options::load_schema_options(
            schema, None, viewer, page,
        )
        .await?;
        self.form.set_async_options(options);
        Ok(())
    }

    /// 事件期整表重载（例如切换维度 Tab 或页头动作后刷新）：清掉本表单草稿、递增重绘键并刷新异步选项。
    pub async fn reload(
        &mut self,
        ctx: &mut EventCtx<'_>,
        schema: &Schema,
        fresh: Value,
    ) -> Result<(), ResourceError> {
        let options = crate::sdui::fields::select::async_options::load_schema_options_with_state(
            schema,
            ctx.viewer(),
            &*ctx,
            &fresh,
            ctx.procedures().ok(),
        )
        .await?;
        self.form.set_async_options(options);
        let preserved = preserved_other_scopes(ctx, self.scope.as_deref());
        ctx.discard_form_values(preserved);
        self.fill(fresh);
        self.version.replace_form();
        Ok(())
    }

    /// 按 `Schema` 派生的校验与脱水器准备提交载荷；支持直接用于工具表单提交。
    pub fn prepare_submit_schema(
        &mut self,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
    ) -> Result<Value, FlyFormSubmitRejection> {
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema.clone());
        self.prepare_submit(&validator, &dehydrator, ctx)
    }

    /// 执行刷新态/版本冲突检查、字段校验、脱水、`PanelDefaults` 文本 trim 与乐观锁版本注入。
    pub fn prepare_submit(
        &mut self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        ctx: &mut EventCtx<'_>,
    ) -> Result<Value, FlyFormSubmitRejection> {
        if self.refresh_pending {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return Err(FlyFormSubmitRejection::RefreshPending);
        }
        self.form_error = None;
        if self.version.requires_reload() {
            self.apply_save_error(ctx, &ResourceError::version_conflict());
            return Err(FlyFormSubmitRejection::VersionConflict);
        }
        let Some(mut data) = self.form.submit(validator, dehydrator, ctx) else {
            return Err(FlyFormSubmitRejection::Validation);
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        if let (Some(field), Value::Object(fields)) = (self.version_field.as_deref(), &mut data) {
            fields.insert(field.to_owned(), self.version.expected().clone());
        }
        Ok(data)
    }

    /// 将保存失败的 `ResourceError` 按字段错/表单错标准化回显。
    pub fn apply_save_error(&mut self, ctx: &mut EventCtx<'_>, error: &ResourceError) {
        self.form_error = form_write_error_scoped(ctx, self.scope.as_deref(), error);
    }

    /// 保存成功后的收尾：根据回读结果清理草稿、检测服务端改写触发重绘，或切入受保护刷新态。
    pub fn finish_save(
        &mut self,
        ctx: &mut EventCtx<'_>,
        dehydrator: &Dehydrator,
        submitted: &Value,
        reloaded: Result<Value, ResourceError>,
    ) -> bool {
        let other_scopes = preserved_other_scopes(ctx, self.scope.as_deref());
        let Ok(fresh) = reloaded else {
            ctx.discard_form_values(other_scopes);
            self.form.fill(self.record.clone());
            self.version.saved();
            self.version.replace_form();
            self.refresh_pending = true;
            let message = i18n::text(&ctx, "fly-saved-reload-failed", &[]);
            self.form_error = Some(message.clone());
            ctx.notify("warning", message);
            return false;
        };
        let mut preserved = preserved_cursors(ctx, self.scope.as_deref(), dehydrator, &fresh);
        preserved.extend(other_scopes);
        let version = self.version_field.as_deref();
        let previous = self.form.current(ctx.fields());
        let submitted_changed = submitted.as_object().is_some_and(|fields| {
            fields
                .keys()
                .any(|key| version != Some(key.as_str()) && previous.get(key) != fresh.get(key))
        });
        let store_changed = self.store_differs(ctx, &preserved, version, &previous, &fresh);
        if submitted_changed || store_changed {
            self.version.replace_form();
        }
        ctx.discard_form_values(preserved);
        if let Some(field) = version {
            self.version.set_expected(fresh[field].clone());
        }
        self.record = fresh.clone();
        self.form.fill(fresh);
        self.version.saved();
        self.refresh_pending = false;
        true
    }

    /// 用只读回读的结果重填表单并退出刷新保护，不触发写接口；回读失败时留在保护态并写入表单错误。
    pub fn finish_reload(
        &mut self,
        ctx: &mut EventCtx<'_>,
        reloaded: Result<Value, ResourceError>,
    ) -> bool {
        let Ok(fresh) = reloaded else {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return false;
        };
        let preserved = preserved_other_scopes(ctx, self.scope.as_deref());
        ctx.discard_form_values(preserved);
        self.fill(fresh);
        self.version.replace_form();
        true
    }

    /// 一步完成校验提交、持久化、回读与成功通知；适合大多数配置页与表单页。
    pub async fn save_and_reload<S, SFut, R, RFut>(
        &mut self,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
        save: S,
        reload: R,
    ) -> FlyFormOutcome
    where
        S: FnOnce(Value) -> SFut,
        SFut: Future<Output = Result<(), ResourceError>>,
        R: FnOnce() -> RFut,
        RFut: Future<Output = Result<Value, ResourceError>>,
    {
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema.clone());
        let Ok(data) = self.prepare_submit(&validator, &dehydrator, ctx) else {
            return FlyFormOutcome::Failed;
        };
        self.pending_confirm = None;
        self.commit_save_and_reload(&dehydrator, data, ctx, save, reload)
            .await
    }

    pub(super) async fn commit_save_and_reload<S, SFut, R, RFut>(
        &mut self,
        dehydrator: &Dehydrator,
        data: Value,
        ctx: &mut EventCtx<'_>,
        save: S,
        reload: R,
    ) -> FlyFormOutcome
    where
        S: FnOnce(Value) -> SFut,
        SFut: Future<Output = Result<(), ResourceError>>,
        R: FnOnce() -> RFut,
        RFut: Future<Output = Result<Value, ResourceError>>,
    {
        if let Err(error) = save(data.clone()).await {
            self.apply_save_error(ctx, &error);
            return FlyFormOutcome::Failed;
        }
        let reloaded = reload().await;
        if self.finish_save(ctx, dehydrator, &data, reloaded) {
            self.notify_saved(ctx);
            FlyFormOutcome::Saved
        } else {
            FlyFormOutcome::SavedReloadFailed
        }
    }

    /// 持久化接口直接返回最新记录快照时的一步提交便捷方法。
    pub async fn submit_with<S, SFut>(
        &mut self,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
        save: S,
    ) -> FlyFormOutcome
    where
        S: FnOnce(Value) -> SFut,
        SFut: Future<Output = Result<Value, ResourceError>>,
    {
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema.clone());
        let Ok(data) = self.prepare_submit(&validator, &dehydrator, ctx) else {
            return FlyFormOutcome::Failed;
        };
        match save(data.clone()).await {
            Ok(fresh) => {
                if self.finish_save(ctx, &dehydrator, &data, Ok(fresh)) {
                    self.notify_saved(ctx);
                    FlyFormOutcome::Saved
                } else {
                    FlyFormOutcome::SavedReloadFailed
                }
            }
            Err(error) => {
                self.apply_save_error(ctx, &error);
                FlyFormOutcome::Failed
            }
        }
    }

    fn notify_saved(&self, ctx: &mut EventCtx<'_>) {
        if let Some(text) = &self.success_notification {
            ctx.notify("success", i18n::label(&ctx, text));
        }
    }

    fn store_differs(
        &self,
        ctx: &EventCtx<'_>,
        preserved: &std::collections::BTreeSet<String>,
        version: Option<&str>,
        previous: &Value,
        fresh: &Value,
    ) -> bool {
        ctx.field_store()
            .as_object()
            .into_iter()
            .flatten()
            .any(|(full, _)| {
                let local = match self.scope.as_deref() {
                    Some(prefix) => {
                        match full.strip_prefix(prefix).and_then(|r| r.strip_prefix('.')) {
                            Some(local) => local,
                            None => return false,
                        }
                    }
                    None => full.as_str(),
                };
                !local.starts_with('$')
                    && !preserved.contains(full)
                    && version != Some(local)
                    && previous.get(local) != fresh.get(local)
            })
    }
}
