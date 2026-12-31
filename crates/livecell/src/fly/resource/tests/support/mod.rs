//! 测试用的资源实现：进程内的一张便签表。四个数据操作都真的改这份集合，页面因此能按结果断言，而不是按调用次数断言。

mod actions;
mod derived;
mod load;

pub use derived::Drafts;

use crate::fly::resource::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::schema::{Rule, Schema};
use crate::sdui::table::{
    MemoryRecords, RecordSource, SharedRecordSource, Table, TableQuery, TableState, record_loader,
};
use crate::sdui::{
    ClosureCtx, MountReason, PageLanguage, TextColumn, TextInput, Viewer, cell_text,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct NotesData {
    pub rows: Vec<Value>,
    pub next_id: u64,
    pub mounts: Vec<MountReason>,
    pub drafts: u64,
    pub access: ResourceAccess,
    pub viewer: Option<Viewer>,
    pub record_access: BTreeMap<u64, ResourceAccess>,
    pub action_access: BTreeMap<(String, Option<u64>), bool>,
    pub action_failure: Option<ResourceError>,
    pub remove_before_bulk_failure: Option<u64>,
    pub action_authorization_failure: Option<ResourceError>,
    pub load_failures: u32,
    pub load_denied: bool,
    pub create_failure: Option<ResourceError>,
    pub delete_failure: Option<ResourceError>,
    pub access_failures: u32,
    pub access_failures_after_action: u32,
    pub vanished: std::collections::BTreeSet<u64>,
    pub access_load: load::InFlight,
    pub action_load: load::InFlight,
    /// 表格自己声明整行地址 `/owners/{id}`。
    pub declares_record_url: bool,
}

#[derive(Clone, Default)]
pub struct Notes(Arc<Mutex<NotesData>>);

impl Notes {
    pub fn seed() -> Self {
        let notes = Self::default();
        {
            let mut data = notes.data();
            data.rows = vec![
                json!({"id": 1, "title": "First note"}),
                json!({"id": 2, "title": "Second note"}),
            ];
            data.next_id = 3;
            data.access = ResourceAccess::all();
        }
        notes
    }

    pub fn titles(&self) -> Vec<String> {
        self.data()
            .rows
            .iter()
            .map(|row| cell_text(row.get("title")))
            .collect()
    }

    pub fn mounts(&self) -> Vec<MountReason> {
        self.data().mounts.clone()
    }

    pub fn set_access(&self, access: ResourceAccess) {
        self.data().access = access;
    }

    pub fn set_record_access(&self, id: u64, access: ResourceAccess) {
        self.data().record_access.insert(id, access);
    }

    pub fn declare_record_url(&self) {
        self.data().declares_record_url = true;
    }

    pub fn require_viewer(&self, viewer: Viewer) {
        self.data().viewer = Some(viewer);
    }

    pub fn allow_action(&self, name: &str, id: Option<u64>, allowed: bool) {
        self.data()
            .action_access
            .insert((name.to_string(), id), allowed);
    }

    pub fn fail_actions(&self) {
        self.fail_actions_with(ResourceError::conflict("Cannot change these notes"));
    }

    pub fn fail_actions_with(&self, error: ResourceError) {
        self.data().action_failure = Some(error);
    }

    /// 接下来的 `count` 次列表取数以可重试错误失败，模拟连接池短暂超时。
    pub fn fail_loads(&self, count: u32) {
        self.data().load_failures = count;
    }

    /// 列表入口放行、取数被 service 拒绝，表格因此停在无权行。
    pub fn deny_loads(&self) {
        self.data().load_denied = true;
    }

    /// 接下来的 `count` 次 `access` 以可重试错误失败，模拟权限表短暂不可达。
    pub fn fail_access(&self, count: u32) {
        self.data().access_failures = count;
    }

    pub fn fail_next_action_authorization(&self, error: ResourceError) {
        self.data().action_authorization_failure = Some(error);
    }

    fn check_viewer(&self, viewer: &Viewer) -> Result<(), ResourceError> {
        if self
            .data()
            .viewer
            .as_ref()
            .is_some_and(|expected| expected != viewer)
        {
            return Err(ResourceError::denied("Viewer scope mismatch"));
        }
        Ok(())
    }

    /// 占号次数。业务的一次性副作用用它代表：重挂重复执行会让它多涨一次。
    pub fn drafts(&self) -> u64 {
        self.data().drafts
    }

    fn data(&self) -> std::sync::MutexGuard<'_, NotesData> {
        self.0.lock().expect("notes data")
    }
}

fn title_field() -> TextInput {
    TextInput::make("title")
        .label("Title")
        .rule(Rule::required())
        .trim()
        .live()
}

impl ResourceContract for Notes {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/notes")
    }

    fn label() -> String {
        "Note".to_string()
    }

    fn plural_label() -> String {
        "Notes".to_string()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        match page.locale().as_str() {
            "zh-CN" => "便签".to_string(),
            _ => Self::label(),
        }
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        match page.locale().as_str() {
            "zh-CN" => "便签".to_string(),
            _ => Self::plural_label(),
        }
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title").sortable().searchable())
    }

    fn table_for(&self, state: &TableState) -> Table {
        let table = Self::table(state);
        if !self.data().declares_record_url {
            return table;
        }
        table.record_url(|ctx: &ClosureCtx<'_>| format!("/owners/{}", cell_text(ctx.get("id"))))
    }

    fn row_links() -> Vec<crate::sdui::Link> {
        vec![Self::history_link()]
    }

    fn form() -> Schema {
        Schema::new().component(title_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("title").label("Title"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.check_viewer(viewer)?;
        self.track(|data| &mut data.access_load).await;
        let mut data = self.data();
        if id.is_none() {
            data.action_load.open_window();
        }
        if data.access_failures > 0 {
            data.access_failures -= 1;
            return Err(ResourceError::failed("Permissions unavailable"));
        }
        data.check_present(id)?;
        Ok(id
            .and_then(|id| data.record_access.get(id).copied())
            .unwrap_or(data.access))
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        let notes = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let notes = notes.clone();
            let viewer = viewer.clone();
            async move {
                notes.check_viewer(&viewer)?;
                if notes.data().load_denied {
                    return Err(ResourceError::denied("Rows withheld").into());
                }
                let snapshot = {
                    let mut data = notes.data();
                    if data.load_failures > 0 {
                        data.load_failures -= 1;
                        None
                    } else {
                        Some(data.rows.clone())
                    }
                };
                let Some(snapshot) = snapshot else {
                    return Err(ResourceError::failed("Database busy").into());
                };
                MemoryRecords::new(snapshot).load(&query).await
            }
        })
    }

    async fn find(&self, viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.check_viewer(viewer)?;
        self.data()
            .rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Note not found"))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let title = cell_text(data.get("title"));
        self.check_viewer(viewer)?;
        let mut notes = self.data();
        let id = notes.next_id;
        notes.next_id += 1;
        notes.rows.push(json!({"id": id, "title": title}));
        notes.create_failure.take().map_or(Ok(id), Err)
    }

    async fn update(&self, viewer: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        let title = cell_text(data.get("title"));
        self.check_viewer(viewer)?;
        let mut notes = self.data();
        let Some(row) = notes
            .rows
            .iter_mut()
            .find(|row| Self::record_id(row) == *id)
        else {
            return Err(ResourceError::not_found("Note not found"));
        };
        row["title"] = json!(title);
        Ok(())
    }

    async fn delete(&self, viewer: &Viewer, id: &u64) -> Result<(), ResourceError> {
        self.check_viewer(viewer)?;
        let mut notes = self.data();
        if let Some(error) = notes.delete_failure.take() {
            return Err(error);
        }
        let before = notes.rows.len();
        notes.rows.retain(|row| Self::record_id(row) != *id);
        if notes.rows.len() == before {
            return Err(ResourceError::not_found("Note not found"));
        }
        Ok(())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        actions::definitions()
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        self.check_viewer(viewer)?;
        self.track(|data| &mut data.action_load).await;
        if let Some(error) = self.data().action_authorization_failure.take() {
            return Err(error);
        }
        self.data().check_present(id)?;
        Ok(self
            .data()
            .action_access
            .get(&(action.to_string(), id.copied()))
            .copied()
            .unwrap_or(false))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.apply_action(viewer, action, target, data)
    }

    /// 记录每次 mount 的来源，并按来源决定要不要占号。重挂不是业务的一次开始，因此只有 `Initial` 才走这条一次性副作用。
    async fn mount_form(
        &self,
        viewer: &Viewer,
        reason: MountReason,
        form: Value,
    ) -> Result<Value, ResourceError> {
        self.check_viewer(viewer)?;
        let mut data = self.data();
        data.mounts.push(reason);
        if reason == MountReason::Initial {
            data.drafts += 1;
        }
        Ok(form)
    }
}
