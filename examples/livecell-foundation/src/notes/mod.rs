//! Resource 四页骨架的最小实现：一份进程内便签表。列表、新建、编辑与详情共用同一份
//! 契约，页面之间只用 URL 跳转，因此浏览器回退与换进程重挂都能重建同一页。

mod actions;
mod export;
#[cfg(test)]
mod tests;

pub(crate) use export::ExportNotes;

use kxed::plugins::livecell::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, MemoryRecords, PageLanguage, RecordSource, Rule, Schema,
    SharedRecordSource, Table, TableQuery, TableState, TextColumn, TextInput, Textarea, Viewer,
};
use kxed::plugins::livecell::LivecellAppCtx;
use kxed::serde_json::{json, Value};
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
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(ResourceError::invalid(format!(
            "Title is limited to {MAX_TITLE_CHARS} characters"
        ))
        .on_field("title"));
    }
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(ResourceError::invalid(format!(
            "Body is limited to {MAX_BODY_CHARS} characters"
        ))
        .on_field("body"));
    }
    Ok(())
}

/// 进程内共享的便签集合。四个数据操作真的改这份集合，页面因此看得到结果。
#[derive(Clone, Default)]
pub struct Notes {
    rows: Arc<Mutex<NotesData>>,
    app: LivecellAppCtx,
}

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

    /// 页面动作经这个句柄提交 Task；句柄在 LivecellPlugin start 之后才可用。
    pub fn with_app(mut self, app: LivecellAppCtx) -> Self {
        self.app = app;
        self
    }

    fn data(&self) -> std::sync::MutexGuard<'_, NotesData> {
        self.rows.lock().expect("notes data")
    }
}

/// 标题在便签之间唯一。重名是与其他记录的冲突而不是输入格式问题，因此不标字段，页面在提交区上方常驻提示。
fn unique(data: &NotesData, title: &str, id: Option<u64>) -> Result<(), ResourceError> {
    let taken = data
        .rows
        .iter()
        .any(|row| cell_text(row.get("title")) == title && Some(Notes::record_id(row)) != id);
    if taken {
        return Err(ResourceError::conflict(format!(
            "A note titled \"{title}\" already exists"
        )));
    }
    Ok(())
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

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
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

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        let rows = self.rows.clone();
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

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.data()
            .rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Note not found"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let title = cell_text(data.get("title"));
        let body = cell_text(data.get("body"));
        checked(&title, &body)?;
        let mut notes = self.data();
        unique(&notes, &title, None)?;
        Ok(notes.insert(title, body))
    }

    async fn update(&self, _viewer: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        let title = cell_text(data.get("title"));
        let body = cell_text(data.get("body"));
        checked(&title, &body)?;
        let mut notes = self.data();
        unique(&notes, &title, Some(*id))?;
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
    }

    async fn delete(&self, _viewer: &Viewer, id: &u64) -> Result<(), ResourceError> {
        let mut notes = self.data();
        let before = notes.rows.len();
        notes.rows.retain(|row| Self::record_id(row) != *id);
        if notes.rows.len() == before {
            return Err(ResourceError::not_found("Note not found"));
        }
        Ok(())
    }

    fn actions() -> Vec<ResourceAction> {
        actions::definitions()
    }

    async fn authorize_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(match (action, id) {
            ("add_sample" | "export", None) => true,
            ("rename" | "append_suffix", Some(id)) => self
                .data()
                .rows
                .iter()
                .any(|row| Self::record_id(row) == *id),
            _ => false,
        })
    }

    async fn run_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        match (action, target) {
            ("export", ActionTarget::Page) => self.export().await.map(drop),
            _ => self.apply_action(action, target, data),
        }
    }
}
