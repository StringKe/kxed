//! 测试用的资源实现：进程内的一张便签表。四个数据操作都真的改这份集合，
//! 页面因此能按结果断言，而不是按调用次数断言。

mod actions;
mod load;

use crate::resource::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceFuture,
    ResourceRoutes,
};
use kxed_livecell_sdui::infolist::{Infolist, TextEntry};
use kxed_livecell_sdui::schema::{Dehydrator, Rule, Schema, Validator};
use kxed_livecell_sdui::table::{
    record_loader, MemoryRecords, RecordSource, Table, TableQuery, TableState,
};
use kxed_livecell_sdui::{cell_text, MountReason, TextColumn, TextInput, Viewer};
use serde_json::{json, Value};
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
    pub action_failure: bool,
    pub action_authorization_failure: bool,
    pub load_failures: u32,
    pub create_failure: Option<ResourceError>,
    pub access_failures: u32,
    pub access_failures_after_action: u32,
    pub vanished: std::collections::BTreeSet<u64>,
    pub access_load: load::InFlight,
    pub action_load: load::InFlight,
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

    pub fn require_viewer(&self, viewer: Viewer) {
        self.data().viewer = Some(viewer);
    }

    pub fn allow_action(&self, name: &str, id: Option<u64>, allowed: bool) {
        self.data()
            .action_access
            .insert((name.to_string(), id), allowed);
    }

    pub fn fail_actions(&self) {
        self.data().action_failure = true;
    }

    /// 接下来的 `count` 次列表取数以可重试错误失败，模拟连接池短暂超时。
    pub fn fail_loads(&self, count: u32) {
        self.data().load_failures = count;
    }

    /// 接下来的 `count` 次 `access` 以可重试错误失败，模拟权限表短暂不可达。
    pub fn fail_access(&self, count: u32) {
        self.data().access_failures = count;
    }

    pub fn fail_action_authorization(&self) {
        self.data().action_authorization_failure = true;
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

    fn record_label(record: &Value) -> String {
        cell_text(record.get("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title").sortable().searchable())
    }

    fn form() -> Schema {
        Schema::new().component(title_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("title").label("Title"))
    }

    fn validator() -> Validator {
        Validator::new().field(&title_field())
    }

    fn dehydrator() -> Dehydrator {
        Dehydrator::new().field(&title_field())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async move {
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
        })
    }

    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        let notes = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let notes = notes.clone();
            let viewer = viewer.clone();
            async move {
                notes.check_viewer(&viewer)?;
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

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            self.check_viewer(viewer)?;
            self.data()
                .rows
                .iter()
                .find(|row| Self::record_id(row) == *id)
                .cloned()
                .ok_or_else(|| ResourceError::not_found("Note not found"))
        })
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, u64> {
        let title = cell_text(data.get("title"));
        Box::pin(async move {
            self.check_viewer(viewer)?;
            let mut notes = self.data();
            let id = notes.next_id;
            notes.next_id += 1;
            notes.rows.push(json!({"id": id, "title": title}));
            notes.create_failure.take().map_or(Ok(id), Err)
        })
    }

    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a u64,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        let title = cell_text(data.get("title"));
        Box::pin(async move {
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
        })
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            self.check_viewer(viewer)?;
            let mut notes = self.data();
            let before = notes.rows.len();
            notes.rows.retain(|row| Self::record_id(row) != *id);
            if notes.rows.len() == before {
                return Err(ResourceError::not_found("Note not found"));
            }
            Ok(())
        })
    }

    fn actions() -> Vec<ResourceAction> {
        actions::definitions()
    }

    fn authorize_action<'a>(
        &'a self,
        viewer: &'a Viewer,
        action: &'a str,
        id: Option<&'a u64>,
    ) -> ResourceFuture<'a, bool> {
        Box::pin(async move {
            self.check_viewer(viewer)?;
            self.track(|data| &mut data.action_load).await;
            if self.data().action_authorization_failure {
                return Err(ResourceError::denied("Action permissions unavailable"));
            }
            self.data().check_present(id)?;
            Ok(self
                .data()
                .action_access
                .get(&(action.to_string(), id.copied()))
                .copied()
                .unwrap_or(false))
        })
    }

    fn run_action<'a>(
        &'a self,
        viewer: &'a Viewer,
        action: &'a str,
        target: &'a ActionTarget<u64>,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.apply_action(viewer, action, target, data) })
    }

    /// 记录每次 mount 的来源，并按来源决定要不要占号。重挂不是业务的一次开始，
    /// 因此只有 `Initial` 才走这条一次性副作用。
    fn mount_form<'a>(
        &'a self,
        viewer: &'a Viewer,
        reason: MountReason,
        form: Value,
    ) -> ResourceFuture<'a, Value> {
        if let Err(error) = self.check_viewer(viewer) {
            return Box::pin(async move { Err(error) });
        }
        let mut data = self.data();
        data.mounts.push(reason);
        if reason == MountReason::Initial {
            data.drafts += 1;
        }
        drop(data);
        Box::pin(async move { Ok(form) })
    }
}
