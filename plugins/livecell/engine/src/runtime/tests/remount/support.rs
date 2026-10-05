use super::super::*;
use crate::ComponentUpdate;
use serde_json::json;
use std::sync::Mutex;

/// 记录 mount reason 的表单页。runtime 层只拥有 field_store 与 store 快照，
/// DOM 由手写 markup 提供；restore 标记与字段外壳属于上层 schema crate。
pub(super) struct FormPage {
    pub(super) reasons: Arc<Mutex<Vec<MountReason>>>,
}

impl LiveComponent for FormPage {
    fn mount<'a>(
        &'a mut self,
        context: &'a mut crate::MountContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        self.reasons.lock().unwrap().push(context.reason());
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut crate::EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: crate::RenderContext<'_>) -> crate::Html {
        crate::Html::dangerously_from_raw("<input name=\"name\"><input name=\"note\">".to_string())
    }
}

/// 在渲染期登记敏感路径的页面：schema 层的 `.sensitive()` 字段最终也走这条 store 登记入口。
pub(super) struct SecretPage;

impl LiveComponent for SecretPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut crate::EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: crate::RenderContext<'_>) -> crate::Html {
        crate::store::sensitive::mark("password");
        crate::Html::dangerously_from_raw(
            "<input name=\"name\"><input name=\"password\">".to_string(),
        )
    }
}

pub(super) fn form_runtime(reasons: Arc<Mutex<Vec<MountReason>>>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    runtime
}

pub(super) fn remount_message(
    dead_page: &str,
    revision: u64,
    event_id: &str,
    target: &str,
    updates: Vec<ComponentUpdate>,
) -> ClientMessage {
    ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: "stale-connection".to_string(),
        page: dead_page.to_string(),
        guard: None,
        csrf: "stale-csrf".to_string(),
        revision,
        event_id: event_id.to_string(),
        kind: crate::ClientKind::Remount,
        target: target.to_string(),
        payload: json!({}),
        updates,
        calls: Vec::new(),
    }
}

pub(super) fn field_update(path: &str, value: serde_json::Value) -> ComponentUpdate {
    ComponentUpdate {
        path: path.to_string(),
        value,
    }
}

pub(super) fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

pub(super) const STORE_SCRIPT: &str =
    "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">";
