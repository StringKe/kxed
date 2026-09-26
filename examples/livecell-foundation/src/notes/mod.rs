//! Resource 四页骨架的最小实现：一份进程内便签表。列表、新建、编辑与详情共用同一份
//! 契约，页面之间只用 URL 跳转，因此浏览器回退与换进程重挂都能重建同一页。

mod actions;
#[cfg(test)]
mod tests;

use kxed::plugins::livecell::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceFuture,
    ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Dehydrator, Infolist, MemoryRecords, RecordSource, Rule, Schema,
    Table, TableQuery, TableState, TextColumn, TextEntry, TextInput, Textarea, Validator, Viewer,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// 匿名访客也能新建与追加，集合条数与单条长度都要有上限，满额时淘汰最早的便签。
pub(super) const MAX_NOTES: usize = 200;
pub(super) const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 2000;

#[derive(Default)]
struct NotesData {
    rows: Vec<Value>,
    next_id: u64,
}

impl NotesData {
    fn insert(&mut self, title: String, body: String) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if self.rows.len() >= MAX_NOTES {
            self.rows.remove(0);
        }
        self.rows
            .push(json!({"id": id, "title": title, "body": body}));
        id
    }
}

fn checked(title: &str, body: &str) -> Result<(), ResourceError> {
    if title.chars().count() > MAX_TITLE_CHARS || body.chars().count() > MAX_BODY_CHARS {
        return Err(ResourceError::conflict(format!(
            "Title is limited to {MAX_TITLE_CHARS} characters and body to {MAX_BODY_CHARS}"
        )));
    }
    Ok(())
}

/// 进程内共享的便签集合。四个数据操作真的改这份集合，页面因此看得到结果。
#[derive(Clone, Default)]
pub struct Notes(Arc<Mutex<NotesData>>);

impl Notes {
    pub fn seed() -> Self {
        let notes = Self::default();
        {
            let mut data = notes.data();
            data.rows = vec![
                json!({"id": 1, "title": "First note", "body": "Seeded on boot"}),
                json!({"id": 2, "title": "Second note", "body": "Also seeded"}),
            ];
            data.next_id = 3;
        }
        notes
    }

    fn data(&self) -> std::sync::MutexGuard<'_, NotesData> {
        self.0.lock().expect("notes data")
    }
}

fn title_field() -> TextInput {
    TextInput::make("title")
        .label("Title")
        .rule(Rule::required())
        .rule(Rule::min_length(3))
        .rule(Rule::max_length(MAX_TITLE_CHARS))
        .trim()
        .live()
}

fn body_field() -> Textarea {
    Textarea::make("body")
        .label("Body")
        .rows(4u16)
        .rule(Rule::max_length(MAX_BODY_CHARS))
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
        Table::make(state)
            .column(TextColumn::make("title").sortable().searchable())
            .column(TextColumn::make("body").limit(40))
    }

    fn form() -> Schema {
        Schema::new()
            .component(title_field())
            .component(body_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("title").label("Title"))
            .entry(TextEntry::make("body").label("Body"))
    }

    fn validator() -> Validator {
        Validator::new().field(&title_field()).field(&body_field())
    }

    fn dehydrator() -> Dehydrator {
        Dehydrator::new().field(&title_field()).field(&body_field())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    fn access<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _id: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async { Ok(ResourceAccess::all()) })
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        let rows = self.0.clone();
        record_loader(move |query: TableQuery| {
            let snapshot = rows.lock().expect("notes data").rows.clone();
            async move {
                MemoryRecords::new(snapshot)
                    .searchable(["title", "body"])
                    .load(&query)
                    .await
            }
        })
    }

    fn find<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            self.data()
                .rows
                .iter()
                .find(|row| Self::record_id(row) == *id)
                .cloned()
                .ok_or_else(|| ResourceError::not_found("Note not found"))
        })
    }

    fn create<'a>(&'a self, _viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, u64> {
        let title = cell_text(data.get("title"));
        let body = cell_text(data.get("body"));
        Box::pin(async move {
            checked(&title, &body)?;
            Ok(self.data().insert(title, body))
        })
    }

    fn update<'a>(
        &'a self,
        _viewer: &'a Viewer,
        id: &'a u64,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        let title = cell_text(data.get("title"));
        let body = cell_text(data.get("body"));
        Box::pin(async move {
            checked(&title, &body)?;
            let mut notes = self.data();
            let Some(row) = notes
                .rows
                .iter_mut()
                .find(|row| Self::record_id(row) == *id)
            else {
                return Err(ResourceError::not_found("Note not found"));
            };
            row["title"] = json!(title);
            row["body"] = json!(body);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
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
        _viewer: &'a Viewer,
        action: &'a str,
        id: Option<&'a u64>,
    ) -> ResourceFuture<'a, bool> {
        Box::pin(async move {
            Ok(match (action, id) {
                ("add_sample", None) => true,
                ("rename" | "append_suffix", Some(id)) => self
                    .data()
                    .rows
                    .iter()
                    .any(|row| Self::record_id(row) == *id),
                _ => false,
            })
        })
    }

    fn run_action<'a>(
        &'a self,
        _viewer: &'a Viewer,
        action: &'a str,
        target: &'a ActionTarget<u64>,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.apply_action(action, target, data) })
    }
}
