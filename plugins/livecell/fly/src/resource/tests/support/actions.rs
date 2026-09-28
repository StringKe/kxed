use super::{title_field, Notes};
use crate::{ActionScope, ActionTarget, ResourceAction, ResourceContract, ResourceError};
use kxed_livecell_sdui::{cell_text, Dehydrator, Modal, Validator, Viewer};
use serde_json::{json, Value};

pub(super) fn definitions() -> Vec<ResourceAction> {
    [
        ("rename", ActionScope::Record),
        ("archive", ActionScope::Record),
        ("duplicate", ActionScope::Record),
        ("rename_selected", ActionScope::Bulk),
        ("add_note", ActionScope::Page),
    ]
    .into_iter()
    .map(|(name, scope)| {
        ResourceAction::new(name, scope)
            .configure(|action| {
                action
                    .label(name)
                    .modal(Modal::make(name).schema([title_field()]))
            })
            .validator(Validator::new().field(&title_field()))
            .dehydrator(Dehydrator::new().field(&title_field()))
    })
    .collect()
}

impl super::NotesData {
    pub(super) fn check_present(&self, id: Option<&u64>) -> Result<(), ResourceError> {
        match id {
            Some(id) if self.vanished.contains(id) => {
                Err(ResourceError::not_found("Note not found"))
            }
            _ => Ok(()),
        }
    }
}

impl Notes {
    /// 模拟另一位管理员删除记录：已加载的表格快照仍含这一行，之后对它的裁决返回 NotFound。
    pub fn vanish(&self, id: u64) {
        let mut data = self.data();
        data.rows.retain(|row| Self::record_id(row) != id);
        data.vanished.insert(id);
    }

    /// 下一次改名动作成功后，接下来的 `count` 次 `access` 以可重试错误失败，模拟写后重载时连接瞬断。
    pub fn fail_access_after_action(&self, count: u32) {
        self.data().access_failures_after_action = count;
    }

    pub(super) fn apply_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.check_viewer(viewer)?;
        let mut notes = self.data();
        notes.action_load.close_window();
        if notes.action_failure {
            return Err(ResourceError::conflict("Cannot change these notes"));
        }
        let title = cell_text(data.get("title"));
        let ids = match (action, target) {
            ("rename", ActionTarget::Record(id)) => vec![*id],
            ("rename_selected", ActionTarget::Bulk(ids)) => ids.clone(),
            ("add_note", ActionTarget::Page) => {
                let id = notes.next_id;
                notes.next_id += 1;
                notes.rows.push(json!({"id": id, "title": title}));
                return Ok(());
            }
            _ => return Err(ResourceError::denied("Unknown action")),
        };
        if !ids
            .iter()
            .all(|id| notes.rows.iter().any(|row| Self::record_id(row) == *id))
        {
            return Err(ResourceError::not_found("Note not found"));
        }
        for row in &mut notes.rows {
            if ids.contains(&Self::record_id(row)) {
                row["title"] = json!(title);
            }
        }
        notes.access_failures += std::mem::take(&mut notes.access_failures_after_action);
        Ok(())
    }
}
