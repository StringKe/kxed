use super::*;
use crate::{ComponentCall, ComponentUpdate};
use serde_json::{json, Value};

/// 预填记录的编辑页：组件 state 带嵌套对象与对象数组，`labels` 只有声明值，`cost` 与 `audit` 不渲染。
struct RecordForm;

const UNRENDERED: &str = "unrendered-cost";
const HIDDEN_ID: &str = "hidden-audit-id";

impl LiveComponent for RecordForm {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn schema_state(&self) -> Value {
        json!({
            "profile": {"name": "Ada", "team": "core"},
            "members": [
                {"id": "a", "email": "x", "cost": UNRENDERED},
                {"id": "b", "email": "y", "cost": UNRENDERED},
            ],
            "audit": [{"id": HIDDEN_ID, "note": UNRENDERED}],
        })
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let state = ctx.schema_state().cloned().unwrap_or(Value::Null);
        let labels = match state.get("labels") {
            Some(Value::Array(items)) => {
                crate::store::rendered::show("labels");
                items.clone()
            }
            _ => {
                let declared = vec![json!("a"), json!("b")];
                crate::store::rendered::declare("labels", declared.clone());
                declared
            }
        };
        crate::store::rendered::show("members");
        let members = state["members"].as_array().cloned().unwrap_or_default();
        let text = |items: &[Value], key: Option<&str>| {
            items
                .iter()
                .map(|item| key.map_or(item, |key| &item[key]))
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("+")
        };
        sink.buf.push_escaped(&format!(
            "name={} team={} ids={} emails={} labels={}",
            state["profile"]["name"].as_str().unwrap_or(""),
            state["profile"]["team"].as_str().unwrap_or(""),
            text(&members, Some("id")),
            text(&members, Some("email")),
            text(&labels, None),
        ));
    }
}

fn batch(mounted: &MountedPage, round: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: round,
        event_id: format!("collections-{round}"),
        kind: ClientKind::Event,
        target: "batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

fn update(path: &str, value: Value) -> Vec<ComponentUpdate> {
    vec![ComponentUpdate {
        path: path.to_string(),
        value,
    }]
}

fn call(method: &str, params: Vec<Value>) -> Vec<ComponentCall> {
    vec![ComponentCall {
        method: method.to_string(),
        params,
        metadata: json!({}),
    }]
}

async fn rendered(runtime: &LivecellRuntime, viewer: &Viewer, message: ClientMessage) -> String {
    let response = runtime.handle(message, viewer).await.unwrap();
    assert_eq!(response.error, None);
    response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.clone()),
            _ => None,
        })
        .expect("field writes re-render the page")
}

#[tokio::test]
async fn field_writes_keep_the_prefilled_record_around_the_edited_path() {
    let runtime = LivecellRuntime::default();
    runtime.page("/edit", || RecordForm).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/edit", None, viewer.clone()).await.unwrap();

    let mut rename = batch(&mounted, 0);
    rename.updates = update("field:profile.name", json!("Grace"));
    let html = rendered(&runtime, &viewer, rename).await;
    assert!(html.contains("name=Grace team=core"), "{html}");

    let mut edit = batch(&mounted, 1);
    edit.updates = update("field:members.0.email", json!("z"));
    let html = rendered(&runtime, &viewer, edit).await;
    assert!(html.contains("ids=a+b emails=z+y"), "{html}");

    let mut add = batch(&mounted, 2);
    add.calls = call(crate::FIELD_ADD, vec![json!("members")]);
    let html = rendered(&runtime, &viewer, add).await;
    assert!(html.contains("ids=a+b+1 emails=z+y"), "{html}");
}

#[tokio::test]
async fn collection_calls_act_on_the_declared_items_the_page_rendered() {
    let runtime = LivecellRuntime::default();
    runtime.page("/edit", || RecordForm).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/edit", None, viewer.clone()).await.unwrap();
    let first = mounted.html.as_str();
    assert!(first.contains("labels=a+b"), "{first}");

    let mut remove = batch(&mounted, 0);
    remove.calls = call(crate::FIELD_REMOVE, vec![json!("labels"), json!(0)]);
    let html = rendered(&runtime, &viewer, remove).await;
    assert!(html.contains("labels=b"), "{html}");

    let mut stale = batch(&mounted, 1);
    stale.calls = call(
        crate::FIELD_REMOVE,
        vec![json!("members.5.phones"), json!(0)],
    );
    let html = rendered(&runtime, &viewer, stale).await;
    assert!(html.contains("ids=a+b "), "{html}");
}

#[tokio::test]
async fn the_store_snapshot_never_carries_component_values_the_page_did_not_render() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime.page("/edit", || RecordForm).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/edit", None, viewer.clone()).await.unwrap();

    let mut edit = batch(&mounted, 0);
    edit.updates = update("field:members.0.email", json!("z"));
    let html = rendered(&runtime, &viewer, edit).await;
    assert!(html.contains("ids=a+b emails=z+y"), "{html}");
    assert!(html.contains("data-livecell-store"), "{html}");
    assert!(!html.contains(UNRENDERED), "{html}");

    // 任意键的下标写入同样只建立引用，不把整条组件 state 拷进快照。
    let mut forged = batch(&mounted, 1);
    forged.updates = update("field:members.1.probe", json!(1));
    let html = rendered(&runtime, &viewer, forged).await;
    assert!(!html.contains(UNRENDERED), "{html}");

    let mut add = batch(&mounted, 2);
    add.calls = call(crate::FIELD_ADD, vec![json!("members")]);
    let html = rendered(&runtime, &viewer, add).await;
    assert!(html.contains("ids=a+b+1 emails=z+y"), "{html}");
    assert!(!html.contains(UNRENDERED), "{html}");
    assert!(!html.contains("\"bytes\""), "{html}");

    // 页面没有渲染的数组既不建引用，也不在快照里留下条目身份或数量。
    let mut probe = batch(&mounted, 3);
    probe.updates = update("field:audit.0.note", json!(1));
    let html = rendered(&runtime, &viewer, probe).await;
    assert!(!html.contains(HIDDEN_ID), "{html}");
    assert!(!html.contains("\"audit\""), "{html}");
}

#[tokio::test]
async fn remount_index_paths_into_arrays_missing_from_the_snapshot_keep_the_other_items() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime.page("/edit", || RecordForm).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/edit", None, viewer.clone()).await.unwrap();
    let remount = ClientMessage {
        kind: ClientKind::Remount,
        target: "/edit".to_string(),
        updates: update("field:members.1.email", json!("w")),
        ..batch(&mounted, 0)
    };
    let remounted = runtime.remount(remount, &viewer, None).await.unwrap();
    let html = match remounted.response.effects.first() {
        Some(Effect::Morph { html, .. }) => html.clone(),
        other => panic!("remount renders the page: {other:?}"),
    };
    assert!(html.contains("ids=a+b emails=x+w"), "{html}");
}
