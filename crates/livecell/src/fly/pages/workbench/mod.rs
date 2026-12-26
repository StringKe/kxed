//! 自定义页面声明式工作台（`PageWorkbench`）与刷新规划（`RefreshPlan`）：
//! 一次注册 `PageTabs`、`FlyForm`、`FlyTable` 与刷新规则，由 `FlyPage` 统一托管挂载、
//! 事件路由、声明式拓扑刷新、作用域代际防串数据、状态聚合与权限撤销清理。

mod engine;
mod parts;

pub(crate) use parts::{FormEntry, TableEntry, TabsEntry, WorkbenchParts, WorkbenchView};

use crate::fly::ResourceError;
use crate::fly::parts::{FlyForm, FlyTable, PageTabs};
use crate::sdui::Schema;
use crate::sdui::table::SharedRecordSource;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

/// 页面内变更信号：描述哪一类部件或动作刚刚完成。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageTrigger {
    /// 指定维度 `PageTabs` 切换了激活项。
    ScopeChanged(&'static str),
    /// 指定 `FlyForm` 提交保存成功。
    FormSaved(&'static str),
    /// 指定 `FlyForm` 触发受保护重载并刷新成功。
    FormReloaded(&'static str),
    /// 指定页头/页内动作执行成功。
    ActionSucceeded(String),
    /// 任意页头/页内动作执行成功。
    AnyActionSucceeded,
    /// 指定 `FlyForm` 的某个字段值发生了变化。
    FieldChanged { form: &'static str, field: String },
    /// 业务自定义信号。
    Custom(&'static str),
}

/// 声明式刷新的目标区块。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefreshTarget {
    /// 同步页面业务模型状态（调用 `PageContract::sync_state`）。
    State,
    /// 重载指定 key 的 `FlyForm`（重取 schema 与初始值并清脏态）。
    Form(&'static str),
    /// 重载指定 key 的 `FlyTable`（按最新 `PageScope` 重建数据源并重拉）。
    Table(&'static str),
    /// 刷新 `State` 以及所有已注册的 `FlyForm` 与 `FlyTable`。
    All,
}

/// 当前页面全部已注册 `PageTabs` 的激活作用域快照与单调递增代际号（防切换范围串数据）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageScope {
    scopes: BTreeMap<&'static str, String>,
    epoch: u64,
}

impl PageScope {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.scopes.get(key).map(String::as_str)
    }

    pub fn get_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.get(key).unwrap_or(default)
    }

    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(super) fn set(&mut self, key: &'static str, slug: String) {
        self.scopes.insert(key, slug);
    }

    pub(super) fn bump_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(super) fn clear(&mut self) {
        self.scopes.clear();
        self.bump_epoch();
    }
}

/// 声明式刷新规则表：登记「哪些信号触发后刷新哪些目标」，运行时按 `State -> Form -> Table` 拓扑序去重执行。
#[derive(Clone, Default)]
pub struct RefreshPlan {
    rules: Vec<(PageTrigger, Vec<RefreshTarget>)>,
}

impl RefreshPlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_scope_change(
        self,
        scope: &'static str,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.on_trigger(PageTrigger::ScopeChanged(scope), targets)
    }

    pub fn on_form_saved(
        self,
        form: &'static str,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.on_trigger(PageTrigger::FormSaved(form), targets)
    }

    pub fn on_form_reloaded(
        self,
        form: &'static str,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.on_trigger(PageTrigger::FormReloaded(form), targets)
    }

    pub fn on_action(
        self,
        action: impl Into<String>,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.on_trigger(PageTrigger::ActionSucceeded(action.into()), targets)
    }

    pub fn on_any_action(self, targets: impl IntoIterator<Item = RefreshTarget>) -> Self {
        self.on_trigger(PageTrigger::AnyActionSucceeded, targets)
    }

    pub fn on_field_change(
        self,
        form: &'static str,
        field: impl Into<String>,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.on_trigger(
            PageTrigger::FieldChanged {
                form,
                field: field.into(),
            },
            targets,
        )
    }

    pub fn on_trigger(
        mut self,
        trigger: PageTrigger,
        targets: impl IntoIterator<Item = RefreshTarget>,
    ) -> Self {
        self.rules.push((trigger, targets.into_iter().collect()));
        self
    }

    pub(super) fn targets_for(&self, triggers: &[PageTrigger]) -> Vec<RefreshTarget> {
        let mut out = Vec::new();
        for trigger in triggers {
            for (when, targets) in &self.rules {
                if when == trigger {
                    for target in targets {
                        if !out.contains(target) {
                            out.push(*target);
                        }
                    }
                }
            }
        }
        out
    }
}

/// 表单异步保存回调返回类型（`'static` future，避免跨 `.await` 借用页面实例）。
pub type FormSubmitFuture = Pin<Box<dyn Future<Output = Result<Value, ResourceError>> + Send>>;

/// 自定义页面工作台：托管 `PageTabs`、`FlyForm`、`FlyTable` 与 `RefreshPlan`。
pub struct PageWorkbench<P> {
    pub(super) tabs: Vec<TabsEntry>,
    pub(super) forms: Vec<FormEntry<P>>,
    pub(super) tables: Vec<TableEntry<P>>,
    pub(super) plan: RefreshPlan,
    pub(super) scope: PageScope,
}

impl<P> Default for PageWorkbench<P> {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            forms: Vec::new(),
            tables: Vec::new(),
            plan: RefreshPlan::default(),
            scope: PageScope::default(),
        }
    }
}

impl<P> PageWorkbench<P> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.forms.is_empty() && self.tables.is_empty()
    }

    /// 读取当前作用域快照（含全部已注册 `PageTabs` 的激活 slug 与代际号）。
    pub fn scope(&self) -> &PageScope {
        &self.scope
    }

    /// 注册一个 URL 同步的维度切换栏；切换时自动更新 `PageScope`、递增代际并触发 `PageTrigger::ScopeChanged(key)`。
    pub fn tabs(&mut self, key: &'static str, tabs: PageTabs) -> &mut Self {
        assert!(
            !self.tabs.iter().any(|t| t.key == key),
            "duplicate PageWorkbench tabs key `{key}`"
        );
        if let Some(slug) = tabs.active_slug() {
            self.scope.set(key, slug.to_owned());
        }
        self.tabs.push(TabsEntry { key, tabs });
        self
    }

    /// 注册一个有状态表单：`schema` 构造表单，`load` 提供初始值，`submit` 执行异步保存并返回最新记录 JSON。
    pub fn form<S, L, Sub, Fut>(
        &mut self,
        key: &'static str,
        form: FlyForm,
        schema: S,
        load: L,
        submit: Sub,
    ) -> &mut Self
    where
        S: Fn(&P, &PageScope) -> Schema + Send + Sync + 'static,
        L: Fn(&P, &PageScope) -> Value + Send + Sync + 'static,
        Sub: Fn(&P, &PageScope, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, ResourceError>> + Send + 'static,
    {
        assert!(
            !self.forms.iter().any(|f| f.key == key),
            "duplicate PageWorkbench form key `{key}`"
        );
        self.forms.push(FormEntry {
            key,
            form,
            schema: Box::new(schema),
            load: Box::new(load),
            submit: Box::new(move |page, scope, data| Box::pin(submit(page, scope, data))),
        });
        self
    }

    /// 注册一个嵌入式表格：`source` 按当前页面状态与 `PageScope` 构造最新数据源。
    pub fn table<Src, R>(&mut self, key: &'static str, table: FlyTable, source: Src) -> &mut Self
    where
        Src: Fn(&P, &PageScope) -> R + Send + Sync + 'static,
        R: Into<SharedRecordSource>,
    {
        assert!(
            !self.tables.iter().any(|t| t.key == key),
            "duplicate PageWorkbench table key `{key}`"
        );
        self.tables.push(TableEntry {
            key,
            table,
            source: Box::new(move |page, scope| source(page, scope).into()),
        });
        self
    }

    /// 登记声明式刷新规则表。
    pub fn refresh(&mut self, plan: RefreshPlan) -> &mut Self {
        self.plan = plan;
        self
    }

    pub(crate) fn view<'a>(&'a self, page: &'a P) -> WorkbenchView<'a, P> {
        WorkbenchView {
            workbench: self,
            page,
        }
    }
}
