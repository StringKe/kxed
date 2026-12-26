use super::super::*;
use crate::ComponentUpdate;
use serde_json::json;
use std::sync::Mutex;

/// 记录 mount reason 的表单页。runtime 层只拥有 field_store 与 store 快照，DOM 由手写 markup 提供；restore 标记与字段外壳属于上层 schema crate。
pub(super) struct FormPage {
    pub(super) reasons: Arc<Mutex<Vec<MountReason>>>,
}

impl LiveComponent for FormPage {
    async fn mount(&mut self, ctx: &mut crate::MountCtx<'_>) -> crate::LiveResult {
        self.reasons.lock().unwrap().push(ctx.reason());
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut crate::EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::PreEscaped(
            "<input name=\"name\" aria-label=\"Name\"><input name=\"note\" aria-label=\"Note\">",
        )
    }
}

/// 在渲染期登记敏感路径的页面：schema 层的 `.sensitive()` 字段最终也走这条 store 登记入口。
pub(super) struct SecretPage;

impl LiveComponent for SecretPage {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut crate::EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: crate::RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::store::sensitive::mark("password");
        crate::PreEscaped(
            "<input name=\"name\" aria-label=\"Name\"><input name=\"password\" aria-label=\"Password\">",
        )
    }
}

pub(super) fn form_runtime(reasons: Arc<Mutex<Vec<MountReason>>>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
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
        last_applied_seq: None,
    }
}

pub(super) fn field_update(path: &str, value: serde_json::Value) -> ComponentUpdate {
    ComponentUpdate {
        path: path.to_string(),
        value,
        part: None,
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

/// 处理一条命令，返回处理后浏览器应显示的整页 HTML；回执可能只带局部补丁，画面没变时什么都不带。
pub(super) async fn page_after(runtime: &LivecellRuntime, message: ClientMessage) -> String {
    let response = runtime.handle(message, &Viewer::anonymous()).await.unwrap();
    assert_eq!(response.error, None);
    runtime.page_last_html(&response.page).await.unwrap()
}

pub(super) const STORE_SCRIPT: &str =
    "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">";
