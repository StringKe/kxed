use super::{title_field, Notes};
use crate::fly::{ActionScope, ActionTarget, ResourceAction, ResourceContract, ResourceError};
use crate::sdui::{cell_text, ClosureCtx, Link, Modal, Select, SelectOption, Viewer};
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
        ResourceAction::new(name, scope).configure(|action| {
            let modal = Modal::make(name);
            let modal = match name {
                "duplicate" => modal.schema((title_field(), source_field())),
                _ => modal.schema([title_field()]),
            };
            action.label(name).modal(modal)
        })
    })
    .chain([retire()])
    .collect()
}

/// 收进「More」、按记录字段决定可见的动作：只有标题是「First note」的记录能下线。
fn retire() -> ResourceAction {
    ResourceAction::new("retire", ActionScope::Record)
        .in_more_menu()
        .configure(|action| {
            action
                .label("retire")
                .color(crate::sdui::Color::Warning)
                .modal(Modal::make("retire"))
                .visible(|ctx: &ClosureCtx<'_>| {
                    ctx.get("title").and_then(serde_json::Value::as_str) == Some("First note")
                })
        })
}

/// 选项按动作所属的记录算出，验证弹窗能读到这条记录。
fn source_field() -> Select {
    Select::make("source").options_with(|ctx: &ClosureCtx<'_>| {
        let title = ctx.record().map(|record| cell_text(record.get("title")));
        title
            .map(|title| SelectOption::new(title.clone(), format!("copy of {title}")))
            .into_iter()
            .collect()
    })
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
    pub fn remove_before_bulk_failure(&self, id: u64) {
        self.data().remove_before_bulk_failure = Some(id);
    }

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

    /// 让这一行显示 `row_links` 的「Open history」链接。
    pub fn with_history(&self, id: u64) {
        let mut data = self.data();
        let row = data.rows.iter_mut().find(|row| row["id"] == id);
        row.expect("seeded row")["history"] = Value::Bool(true);
    }

    /// 只在带 `history` 的行出现，种子行没有它，其余用例的行操作不变。
    pub(super) fn history_link() -> Link {
        let url = |ctx: &ClosureCtx<'_>| format!("/notes/{}/history", cell_text(ctx.get("id")));
        let shown = |ctx: &ClosureCtx<'_>| ctx.get("history") == Some(&Value::Bool(true));
        Link::make("Open history", url).visible(shown)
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
        if let Some(error) = &notes.action_failure {
            return Err(error.clone());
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
        if let (ActionTarget::Bulk(_), Some(id)) = (target, notes.remove_before_bulk_failure) {
            assert!(ids.contains(&id));
            notes.remove_before_bulk_failure = None;
            notes.rows.retain(|row| Self::record_id(row) != id);
            return Err(ResourceError::conflict("Later note conflicts"));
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
