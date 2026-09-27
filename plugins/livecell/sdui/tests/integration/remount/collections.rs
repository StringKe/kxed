//! 保存后重挂：快照里的集合引用按条目身份绑到重新取回的记录上，绑不上时整份让位给记录。

use super::support::*;
use kxed_livecell_sdui::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// 编辑页：每次 mount 从共享的 `db` 取记录，保存把提交面写回 `db`。
struct MembersForm {
    db: Arc<Mutex<Value>>,
    form: FormState,
}

impl LiveComponent for MembersForm {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if !self.form.apply(&event) && event.target == "save" {
                *self.db.lock().unwrap() = self.form.current(context.fields());
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(
            Repeater::make("members").schema(Schema::new().component(TextInput::make("email"))),
        )
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

/// 一个 runtime 代表一个进程；两个 runtime 共用 `db` 即是同一份持久化记录。
fn process(db: &Arc<Mutex<Value>>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    let db = db.clone();
    runtime
        .page("/members", move || {
            let mut form = FormState::new();
            form.fill(db.lock().unwrap().clone());
            MembersForm {
                db: db.clone(),
                form,
            }
        })
        .unwrap();
    runtime
}

fn record() -> Arc<Mutex<Value>> {
    Arc::new(Mutex::new(json!({"members": [
        {"id": "a", "email": "x"},
        {"id": "b", "email": "y"},
    ]})))
}

fn command(
    page: &MountedPage,
    revision: u64,
    id: &str,
    calls: Vec<ComponentCall>,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: id.to_string(),
        kind: ClientKind::Event,
        target: "batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls,
    }
}

fn invoke(method: &str, params: Vec<Value>) -> Vec<ComponentCall> {
    vec![ComponentCall {
        method: method.to_string(),
        params,
        metadata: json!({}),
    }]
}

/// 浏览器重挂时对快照的展开：数组整值写回。
fn snapshot_members(html: &str) -> Value {
    let start = html.find(STORE_SCRIPT).expect("store snapshot") + STORE_SCRIPT.len();
    let end = start + html[start..].find("</script>").expect("snapshot end");
    let store: Value = serde_json::from_str(&html[start..end]).expect("snapshot is JSON");
    store["members"].clone()
}

/// 在 owner 进程里执行 `edit`，返回快照里的 members；随后由另一个进程按快照重挂。
async fn remount_after(
    db: &Arc<Mutex<Value>>,
    edit: Vec<ComponentCall>,
    save: bool,
) -> (Remounted, String) {
    let owner = process(db);
    let viewer = Viewer::anonymous();
    let page = owner.mount("/members", None, viewer.clone()).await.unwrap();
    let edited = owner
        .handle(command(&page, page.revision, "edit", edit), &viewer)
        .await
        .unwrap();
    assert_eq!(edited.error, None);
    let members = snapshot_members(morph_html(&edited));
    if save {
        let saved = owner
            .handle(
                command(&page, edited.revision, "save", invoke("save", Vec::new())),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(saved.error, None);
    }
    let survivor = process(db);
    let message = remount_message(
        &page.page,
        9,
        "r1",
        "/members",
        vec![field_update("field:members", members)],
    );
    let remounted = survivor.remount(message, &viewer, None).await.unwrap();
    let html = morph_html(&remounted.response).to_string();
    (remounted, html)
}

fn item_keys(html: &str) -> Vec<&str> {
    html.split("data-livecell-key=\"repeater:members:")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

#[tokio::test]
async fn a_saved_removal_replays_onto_the_refetched_record_by_item_key() {
    let db = record();
    let (remounted, html) = remount_after(
        &db,
        invoke(FIELD_REMOVE, vec![json!("members"), json!(0)]),
        true,
    )
    .await;
    assert_eq!(
        db.lock().unwrap()["members"],
        json!([{"id": "b", "email": "y"}])
    );
    assert_eq!(item_keys(&html), ["b"], "{html}");
    assert!(html.contains("value=\"y\""), "{html}");
    assert_eq!(remounted.restored, 1);
}

#[tokio::test]
async fn a_saved_reorder_is_not_applied_twice_on_remount() {
    let db = record();
    let reorder = invoke(FIELD_REORDER, vec![json!("members"), json!(0), json!(1)]);
    let (_, html) = remount_after(&db, reorder, true).await;
    assert_eq!(db.lock().unwrap()["members"][0]["id"], json!("b"));
    assert_eq!(item_keys(&html), ["b", "a"], "{html}");
}

#[tokio::test]
async fn an_overlay_on_an_item_deleted_meanwhile_is_dropped_whole() {
    let db = record();
    let owner = process(&db);
    let viewer = Viewer::anonymous();
    let page = owner.mount("/members", None, viewer.clone()).await.unwrap();
    let mut edit = command(&page, page.revision, "edit", Vec::new());
    edit.updates = vec![field_update("field:members.1.email", json!("z"))];
    let edited = owner.handle(edit, &viewer).await.unwrap();
    let members = snapshot_members(morph_html(&edited));
    // 另一个用户在重挂之前删掉了 b。
    *db.lock().unwrap() = json!({"members": [{"id": "a", "email": "x"}]});
    let message = remount_message(
        &page.page,
        9,
        "r1",
        "/members",
        vec![field_update("field:members", members)],
    );
    let remounted = process(&db).remount(message, &viewer, None).await.unwrap();
    let html = morph_html(&remounted.response);
    assert_eq!(item_keys(html), ["a"], "{html}");
    assert!(!html.contains("value=\"z\""), "{html}");
    assert_eq!(remounted.restored, 0);
}
