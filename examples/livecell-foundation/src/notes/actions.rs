use super::{title_field, Notes};
use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ResourceAction, ResourceContract, ResourceError,
};
use kxed::plugins::livecell::sdui::{cell_text, Dehydrator, Modal, Rule, TextInput, Validator};
use serde_json::{json, Value};

pub(super) fn definitions() -> Vec<ResourceAction> {
    let suffix = suffix_field();
    vec![
        ResourceAction::new("rename", ActionScope::Record)
            .configure(|action| {
                action
                    .label("Rename")
                    .modal(Modal::make("Rename note").schema([title_field()]))
            })
            .validator(Validator::new().field(&title_field()))
            .dehydrator(Dehydrator::new().field(&title_field())),
        ResourceAction::new("append_suffix", ActionScope::Bulk)
            .configure(|action| {
                action
                    .label("Append suffix")
                    .modal(Modal::make("Append to selected notes").schema([suffix_field()]))
            })
            .validator(Validator::new().field(&suffix))
            .dehydrator(Dehydrator::new().field(&suffix)),
        ResourceAction::new("add_sample", ActionScope::Page).configure(|action| {
            action
                .label("Add sample")
                .requires_confirmation()
                .modal_heading("Add a sample note")
        }),
    ]
}

fn suffix_field() -> TextInput {
    TextInput::make("suffix")
        .label("Suffix")
        .rule(Rule::required())
        .trim()
        .live()
}

impl Notes {
    pub(super) fn apply_action(
        &self,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let mut notes = self.data();
        let ids = match (action, target) {
            ("rename", ActionTarget::Record(id)) => vec![*id],
            ("append_suffix", ActionTarget::Bulk(ids)) => ids.clone(),
            ("add_sample", ActionTarget::Page) => {
                let id = notes.next_id;
                notes.next_id += 1;
                notes.rows.push(json!({"id": id, "title": format!("Sample note {id}"), "body": "Created by a page action"}));
                return Ok(());
            }
            _ => return Err(ResourceError::denied("This action is not allowed")),
        };
        if !ids
            .iter()
            .all(|id| notes.rows.iter().any(|row| Self::record_id(row) == *id))
        {
            return Err(ResourceError::not_found("Note not found"));
        }
        for row in &mut notes.rows {
            if ids.contains(&Self::record_id(row)) {
                row["title"] = match action {
                    "rename" => json!(cell_text(data.get("title"))),
                    _ => json!(format!(
                        "{} {}",
                        cell_text(row.get("title")),
                        cell_text(data.get("suffix"))
                    )),
                };
            }
        }
        Ok(())
    }
}
