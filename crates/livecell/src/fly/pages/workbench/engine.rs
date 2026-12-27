//! 工作台运行时编排引擎：负责托管部件的挂载、事件路由、声明式拓扑刷新与作用域代际保护。

use super::{PageTrigger, PageWorkbench, RefreshTarget};
use crate::fly::ResourceError;
use crate::fly::pages::PageContract;
use crate::fly::parts::FlyFormOutcome;
use crate::sdui::table::TableEvent;
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx, MountCtx, SchemaEventOutcome};

impl<P: PageContract> PageWorkbench<P> {
    /// 挂载全部已注册部件：先同步所有 `PageTabs` 构造初始 `PageScope`，再调 `page.sync_state`，最后挂载表单与表格。
    pub(crate) async fn mount_parts(
        &mut self,
        page: &mut P,
        ctx: &mut MountCtx<'_>,
    ) -> Result<(), ResourceError> {
        for entry in &mut self.tabs {
            entry.tabs.sync_mount(ctx);
            if let Some(slug) = entry.tabs.active_slug() {
                self.scope.set(entry.key, slug.to_owned());
            }
        }
        page.sync_state(&self.scope, ctx.viewer()).await?;
        for entry in &mut self.forms {
            let schema = (entry.schema)(page, &self.scope);
            let initial = (entry.load)(page, &self.scope);
            entry.form.load(ctx, &schema, initial).await?;
        }
        for entry in &mut self.tables {
            let source = (entry.source)(page, &self.scope);
            entry.table.set_source(source);
            entry.table.mount(ctx).await?;
        }
        Ok(())
    }

    /// 将页面事件按确定顺序路由到已注册部件（`PageTabs` -> `FlyForm` -> `FlyTable`）；
    /// 返回 `Ok(true)` 表示事件已被工作台认领并完成声明式刷新。
    pub(crate) async fn dispatch_event(
        &mut self,
        page: &mut P,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<bool, ResourceError> {
        // 1. 维度 Tab 切换：更新 PageScope、递增代际、清理表单瞬态并触发 ScopeChanged。
        for entry in &mut self.tabs {
            if let Some(slug) = entry.tabs.handle_event(event, ctx) {
                let key = entry.key;
                self.scope.set(key, slug);
                self.scope.bump_epoch();
                for f in &mut self.forms {
                    f.form.set_form_error(None);
                }
                self.run_refresh(page, &[PageTrigger::ScopeChanged(key)], true, ctx)
                    .await?;
                return Ok(true);
            }
        }

        // 2. 嵌入式表格事件（精确匹配 `$table.<name>.*` 与表内动作，先于无 scope 表单防止吞掉表格字段事件）。
        for entry in &mut self.tables {
            if entry.table.handle_event(event, ctx).await != TableEvent::Ignored {
                return Ok(true);
            }
        }

        // 3. 表单字段变更 / 远程选项搜索 / 提交 / 受保护重载。
        for idx in 0..self.forms.len() {
            if matches!(event.operation, ComponentOperation::Update { .. }) {
                let schema = (self.forms[idx].schema)(page, &self.scope);
                match self.forms[idx]
                    .form
                    .handle_schema_event(&schema, event, ctx)
                    .await?
                {
                    SchemaEventOutcome::Ignored => {}
                    SchemaEventOutcome::Handled => return Ok(true),
                    SchemaEventOutcome::Changed(change) => {
                        if change.is_changed() {
                            let trigger = PageTrigger::FieldChanged {
                                form: self.forms[idx].key,
                                field: change.field().to_owned(),
                            };
                            self.run_refresh(page, &[trigger], false, ctx).await?;
                        }
                        return Ok(true);
                    }
                }
            }
            if self.forms[idx].form.is_submit_event(event) {
                let entry = &mut self.forms[idx];
                let key = entry.key;
                let epoch = self.scope.epoch();
                let scope_snap = self.scope.clone();
                let schema = (entry.schema)(page, &scope_snap);
                let submit_fn = &entry.submit;
                let outcome = entry
                    .form
                    .submit_with(&schema, ctx, |data| submit_fn(page, &scope_snap, data))
                    .await;
                if outcome == FlyFormOutcome::Saved && self.scope.epoch() == epoch {
                    self.run_refresh(page, &[PageTrigger::FormSaved(key)], false, ctx)
                        .await?;
                }
                return Ok(true);
            }
            if self.forms[idx].form.is_reload_event(event) {
                let key = self.forms[idx].key;
                page.sync_state(&self.scope, ctx.viewer()).await?;
                let fresh = (self.forms[idx].load)(page, &self.scope);
                if self.forms[idx].form.finish_reload(ctx, Ok(fresh)) {
                    self.run_refresh(page, &[PageTrigger::FormReloaded(key)], false, ctx)
                        .await?;
                }
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// 按 `RefreshPlan` 拓扑序（`State -> Form -> Table`）去重刷新受影响区块；
    /// `reset_table_pages` 在切换范围时为 `true`，确保表格页码回到第 1 页不串数据。
    pub(crate) async fn run_refresh(
        &mut self,
        page: &mut P,
        triggers: &[PageTrigger],
        reset_table_pages: bool,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let targets = self.plan.targets_for(triggers);
        if targets.is_empty() {
            return Ok(());
        }
        let refresh_all = targets.contains(&RefreshTarget::All);
        if refresh_all || targets.contains(&RefreshTarget::State) {
            page.sync_state(&self.scope, ctx.viewer()).await?;
        }
        for entry in &mut self.forms {
            if refresh_all || targets.contains(&RefreshTarget::Form(entry.key)) {
                let schema = (entry.schema)(page, &self.scope);
                let initial = (entry.load)(page, &self.scope);
                entry.form.reload(ctx, &schema, initial).await?;
            }
        }
        for entry in &mut self.tables {
            if refresh_all || targets.contains(&RefreshTarget::Table(entry.key)) {
                let source = (entry.source)(page, &self.scope);
                if reset_table_pages {
                    entry.table.state_mut().reset_page();
                    entry.table.reload_source_keeping_url(source, ctx).await?;
                } else {
                    entry.table.reload_with_source(source, ctx).await?;
                }
            }
        }
        Ok(())
    }
}
