use kxed_livecell_sdui::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::Mutex;

/// 记录 mount reason 的表单页：一个 live 字段、一个非 live 字段、
/// 一个多选 combobox 与一个 file upload，覆盖 restore 标记的全部分支。
pub(super) struct FormPage {
    pub(super) reasons: Arc<Mutex<Vec<MountReason>>>,
}

impl LiveComponent for FormPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.reasons.lock().unwrap().push(context.reason());
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::fragment([
            context.render(TextInput::make("name").live()),
            context.render(TextInput::make("note")),
            context.render(
                Select::make("region")
                    .options([SelectOption::new("eu", "EU"), SelectOption::new("us", "US")])
                    .multiple()
                    .searchable(),
            ),
            context.render(FileUpload::make("attachment")),
        ])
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
        version: PROTOCOL_VERSION,
        connection: "stale-connection".to_string(),
        page: dead_page.to_string(),
        guard: None,
        csrf: "stale-csrf".to_string(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Remount,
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

/// 敏感字段页：password 默认敏感，显式 restorable() 的 password 回到默认行为。
pub(super) struct SecretsPage;

impl LiveComponent for SecretsPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::fragment([
            context.render(TextInput::make("name").live()),
            context.render(TextInput::make("password").password().live()),
            context.render(TextInput::make("pin").password().restorable()),
        ])
    }
}

pub(super) fn write(
    mounted: &MountedPage,
    revision: u64,
    path: &str,
    value: &str,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision,
        event_id: format!("e{revision}-{path}"),
        kind: ClientKind::Event,
        target: format!("field:{path}"),
        payload: json!({"value": value}),
        updates: vec![field_update(&format!("field:{path}"), json!(value))],
        calls: Vec::new(),
    }
}
