use super::{title_field, Notes, MAX_TITLE_CHARS};
use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ResourceAction, ResourceContract, ResourceError,
};
use kxed::plugins::livecell::sdui::{cell_text, Modal, Rule, TextInput};
use kxed::serde_json::{json, Value};

pub(super) fn definitions() -> Vec<ResourceAction> {
    vec![
        ResourceAction::new("rename", ActionScope::Record).configure(|action| {
            action
                .label("Rename")
                .modal(Modal::make("Rename note").schema([title_field()]))
        }),
        ResourceAction::new("append_suffix", ActionScope::Bulk).configure(|action| {
            action
                .label("Append suffix")
                .modal(Modal::make("Append to selected notes").schema([suffix_field()]))
        }),
        ResourceAction::new("add_sample", ActionScope::Page).configure(|action| {
            action
                .label("Add sample")
                .requires_confirmation()
                .modal_heading("Add a sample note")
        }),
        ResourceAction::new("export", ActionScope::Page).configure(|action| {
            action
                .label("Export")
                .requires_confirmation()
                .modal_heading("Export notes in the background")
        }),
    ]
}

fn suffix_field() -> TextInput {
    TextInput::make("suffix")
        .label("Suffix")
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_TITLE_CHARS))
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
                let title = format!("Sample note {}", notes.next_id);
                notes.insert(title, "Created by a page action".to_owned());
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
        let title_of = |row: &Value| match action {
            "rename" => cell_text(data.get("title")),
            _ => format!(
                "{} {}",
                cell_text(row.get("title")),
                cell_text(data.get("suffix"))
            ),
        };
        let too_long = notes.rows.iter().any(|row| {
            ids.contains(&Self::record_id(row)) && title_of(row).chars().count() > MAX_TITLE_CHARS
        });
        if too_long {
            let field = if action == "rename" {
                "title"
            } else {
                "suffix"
            };
            return Err(ResourceError::invalid(format!(
                "Title is limited to {MAX_TITLE_CHARS} characters"
            ))
            .on_field(field));
        }
        for row in &mut notes.rows {
            if ids.contains(&Self::record_id(row)) {
                let title = title_of(&*row);
                row["title"] = json!(title);
            }
        }
        Ok(())
    }
}
