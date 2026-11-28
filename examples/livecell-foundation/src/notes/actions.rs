use super::procedures::{add_sample, append_suffix, export_notes, rename_note};
use super::{title_input, Notes, MAX_TITLE_CHARS};
use kxed::plugins::livecell::fly::{ActionScope, ResourceAction};
use kxed::plugins::livecell::sdui::{cell_text, Modal, TextInput};
use kxed::prelude::{AppErr, StatusCode};
use kxed::serde_json::json;

pub(super) fn definitions() -> Vec<ResourceAction> {
    vec![
        ResourceAction::new("rename", ActionScope::Record)
            .configure(|action| {
                action
                    .label("Rename")
                    .modal(Modal::make("Rename note").schema([title_input()]))
            })
            .run(rename_note),
        ResourceAction::new("append_suffix", ActionScope::Bulk)
            .configure(|action| {
                action
                    .label("Append suffix")
                    .modal(Modal::make("Append to selected notes").schema([suffix_field()]))
            })
            .run(append_suffix),
        ResourceAction::new("add_sample", ActionScope::Page)
            .configure(|action| {
                action
                    .label("Add sample")
                    .requires_confirmation()
                    .modal_heading("Add a sample note")
            })
            .run(add_sample),
        ResourceAction::new("export", ActionScope::Page)
            .configure(|action| {
                action
                    .label("Export")
                    .requires_confirmation()
                    .modal_heading("Export notes in the background")
            })
            .run(export_notes),
    ]
}

fn suffix_field() -> TextInput {
    TextInput::make("suffix")
        .label("Suffix")
        .required()
        .trim()
        .live()
}

fn too_long(field: &str) -> AppErr {
    let message = format!("Title is limited to {MAX_TITLE_CHARS} characters");
    AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, message.clone()).with_field_error(field, message)
}

fn missing() -> AppErr {
    AppErr::new(StatusCode::NOT_FOUND, "Note not found")
}

impl Notes {
    pub(super) fn rename(&self, id: u64, title: &str) -> Result<(), AppErr> {
        let mut notes = self.data();
        let row = notes
            .rows
            .iter_mut()
            .find(|row| Self::id_of(row) == id)
            .ok_or_else(missing)?;
        row["title"] = json!(title);
        Ok(())
    }

    pub(super) fn append_suffix(&self, ids: &[u64], suffix: &str) -> Result<(), AppErr> {
        let mut notes = self.data();
        if !ids
            .iter()
            .all(|id| notes.rows.iter().any(|row| Self::id_of(row) == *id))
        {
            return Err(missing());
        }
        let appended =
            |row: &kxed::serde_json::Value| format!("{} {suffix}", cell_text(row.get("title")));
        let selected = |row: &kxed::serde_json::Value| ids.contains(&Self::id_of(row));
        if notes
            .rows
            .iter()
            .any(|row| selected(row) && appended(row).chars().count() > MAX_TITLE_CHARS)
        {
            return Err(too_long("suffix"));
        }
        for row in notes.rows.iter_mut().filter(|row| selected(row)) {
            row["title"] = json!(appended(row));
        }
        Ok(())
    }

    pub(super) fn add_sample(&self) -> u64 {
        let mut notes = self.data();
        let title = format!("Sample note {}", notes.next_id);
        notes.insert(title, "Created by a page action".to_owned())
    }
}
