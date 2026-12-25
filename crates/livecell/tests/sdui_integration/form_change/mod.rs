//! 普通 `FormState` 的服务端字段变化回调端到端测试与最小级联下拉样例：
//! 覆盖 `Select::live` 切换清空依赖字段与旧查询结果、同消息多操作顺序、断线重连不重放不丢值、旧表单卸载与切换清理，以及 `$table.*` 隔离。

mod cleanup;

use kxed_livecell::sdui::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const STORE_SCRIPT: &str =
    "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">";

fn matches_for(game: &str) -> Vec<SelectOption> {
    match game {
        "teen_patti" => vec![
            SelectOption::new("TP-101", "印度三张牌 #101"),
            SelectOption::new("TP-102", "印度三张牌 #102"),
        ],
        "ak47" => vec![
            SelectOption::new("AK-201", "AK47 锦标赛 #201"),
            SelectOption::new("AK-202", "AK47 锦标赛 #202"),
        ],
        "rummy" => vec![SelectOption::new("RM-301", "拉米主赛 #301")],
        _ => Vec::new(),
    }
}

/// 最小级联下拉样例：普通 `FormState` 承载「游戏 -> 关联赛事编号」级联选择与服务端查询结果。
struct CascadeQueryPage {
    form: FormState,
    results: Vec<String>,
    events: Arc<Mutex<Vec<String>>>,
    last_queried: Arc<Mutex<Option<Value>>>,
    table_updates: Arc<Mutex<Vec<String>>>,
}

impl CascadeQueryPage {
    fn new(
        events: Arc<Mutex<Vec<String>>>,
        last_queried: Arc<Mutex<Option<Value>>>,
        table_updates: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        let log = events.clone();
        let mut form = FormState::new()
            .on_change("game", move |change, form| {
                log.lock().unwrap().push(format!(
                    "watcher:game:{}->{}",
                    change.previous_str().unwrap_or("<none>"),
                    change.as_str().unwrap_or("<none>")
                ));
                form.clear("match_id");
            })
            .on_change("match_id", {
                let log = events.clone();
                move |change, _form| {
                    log.lock().unwrap().push(format!(
                        "watcher:match_id:{}->{}",
                        change.previous_str().unwrap_or("<none>"),
                        change.as_str().unwrap_or("<none>")
                    ));
                }
            });
        form.fill(json!({
            "game": "teen_patti",
            "match_id": "TP-101",
        }));
        Self {
            form,
            results: vec!["TP-101 历史对局".to_owned()],
            events,
            last_queried,
            table_updates,
        }
    }
}

impl LiveComponent for CascadeQueryPage {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.apply_with(&event, ctx, |change, _form| {
            if change.field() == "game" {
                self.results.clear();
                self.events
                    .lock()
                    .unwrap()
                    .push("inline:clear_results".into());
            }
        }) {
            return Ok(());
        }
        if let Some(path) = event.target.strip_prefix("field:$table.") {
            self.table_updates
                .lock()
                .unwrap()
                .push(format!("{path}={}", event.payload["value"]));
            return Ok(());
        }
        if event.target == "query" {
            let current = self.form.current(ctx.fields());
            let game = current["game"].as_str().unwrap_or_default().to_owned();
            let match_id = current["match_id"].as_str().unwrap_or_default().to_owned();
            *self.last_queried.lock().unwrap() = Some(current);
            self.results = vec![format!("查询结果:{game}:{match_id}")];
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        let schema = Schema::new()
            .component(
                Select::make("game")
                    .label("游戏")
                    .options([
                        SelectOption::new("teen_patti", "印度三张牌"),
                        SelectOption::new("ak47", "AK47"),
                        SelectOption::new("rummy", "拉米"),
                    ])
                    .clearable()
                    .live(),
            )
            .component(
                Select::make("match_id")
                    .label("关联赛事编号")
                    .options_with(|c| {
                        let game = c.get("game").and_then(Value::as_str).unwrap_or_default();
                        matches_for(game)
                    })
                    .clearable()
                    .live(),
            );
        let results = self.results.join(",");
        let dirty = if self.form.is_dirty() {
            "true"
        } else {
            "false"
        };
        view! {
            <section data-dirty={dirty}>
                {ctx.render_ref(&schema)}
                <button type="button" data-livecell-click="query">"查询"</button>
                <div data-results="">{&results}</div>
            </section>
        }
    }
}

fn runtime_with(
    events: Arc<Mutex<Vec<String>>>,
    last_queried: Arc<Mutex<Option<Value>>>,
    table_updates: Arc<Mutex<Vec<String>>>,
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/matches", move || {
            CascadeQueryPage::new(events.clone(), last_queried.clone(), table_updates.clone())
        })
        .unwrap();
    runtime
}

fn snapshot_store(html: &str) -> Value {
    let start = html.find(STORE_SCRIPT).expect("store snapshot") + STORE_SCRIPT.len();
    let end = start + html[start..].find("</script>").expect("snapshot end");
    serde_json::from_str(&html[start..end]).expect("snapshot json")
}

/// 复现场景：原生 `Select.live` 从「印度三张牌」切到「AK47」，服务端触发变化回调并清空关联赛事与旧查询结果；
/// 重复点选同一选项不误触发；点击清除按钮视为值变化并清空依赖。
#[tokio::test]
async fn select_live_change_on_plain_form_clears_dependent_match_and_stale_results() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let queried = Arc::new(Mutex::new(None));
    let tables = Arc::new(Mutex::new(Vec::new()));
    let runtime = runtime_with(events.clone(), queried.clone(), tables);
    let mut page = runtime.test("/matches", Viewer::anonymous()).await.unwrap();

    page.assert_see("印度三张牌")
        .assert_see("TP-101")
        .assert_see("TP-101 历史对局");

    let reply = page
        .call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert_eq!(
        *events.lock().unwrap(),
        vec!["watcher:game:teen_patti->ak47", "inline:clear_results"]
    );
    page.assert_see("AK47")
        .assert_see("AK-201")
        .assert_dont_see("TP-101 历史对局");
    let store = snapshot_store(page.html());
    assert_eq!(store["game"], json!("ak47"));
    assert_eq!(store["match_id"], json!(""));

    // 选新赛事并查询，再重复点选当前已选中的 AK47，不能误清空赛事与新查询结果。
    page.call(FIELD_SELECT, [json!("match_id"), json!("AK-201")])
        .await
        .unwrap();
    page.call("query", []).await.unwrap();
    page.assert_see("查询结果:ak47:AK-201");
    events.lock().unwrap().clear();

    page.call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert!(
        events.lock().unwrap().is_empty(),
        "re-selecting the same option must not fire change callbacks"
    );
    page.assert_see("查询结果:ak47:AK-201");

    // 清除按钮发送空串，值由 "ak47" 变为 ""，应触发变化回调并清空关联赛事与结果。
    page.call(FIELD_SELECT, [json!("game"), json!("")])
        .await
        .unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        vec!["watcher:game:ak47->", "inline:clear_results"]
    );
    page.assert_dont_see("查询结果:ak47:AK-201");
    assert_eq!(snapshot_store(page.html())["match_id"], json!(""));
}

/// 同一条消息多操作顺序：先改关联字段再切主字段、先切主字段再选关联字段、先切主字段再触发查询。
#[tokio::test]
async fn same_message_multi_operation_order_matches_client_sequence() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let queried = Arc::new(Mutex::new(None));
    let tables = Arc::new(Mutex::new(Vec::new()));
    let runtime = runtime_with(events.clone(), queried.clone(), tables);
    let mut page = runtime.test("/matches", Viewer::anonymous()).await.unwrap();

    // 1) update(match_id=TP-102) + call($field.select game=ak47)
    let reply = page
        .set("field:match_id", "TP-102")
        .call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            "watcher:match_id:TP-101->TP-102",
            "watcher:game:teen_patti->ak47",
            "inline:clear_results",
        ]
    );
    let store = snapshot_store(page.html());
    assert_eq!(store["game"], json!("ak47"));
    assert_eq!(store["match_id"], json!(""));

    // 2) call($field.select game=rummy) + call($field.select match_id=RM-301)
    events.lock().unwrap().clear();
    let reply = page
        .batch([
            (FIELD_SELECT, vec![json!("game"), json!("rummy")]),
            (FIELD_SELECT, vec![json!("match_id"), json!("RM-301")]),
        ])
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            "watcher:game:ak47->rummy",
            "inline:clear_results",
            "watcher:match_id:->RM-301",
        ]
    );
    let store = snapshot_store(page.html());
    assert_eq!(store["game"], json!("rummy"));
    assert_eq!(store["match_id"], json!("RM-301"));

    // 3) call($field.select game=ak47) + call(query)
    events.lock().unwrap().clear();
    let reply = page
        .batch([
            (FIELD_SELECT, vec![json!("game"), json!("ak47")]),
            ("query", vec![]),
        ])
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert_eq!(
        *queried.lock().unwrap(),
        Some(json!({"game": "ak47", "match_id": ""}))
    );
    page.assert_see("查询结果:ak47:");
}

/// 断线重连（remount）：重连不重放旧变化、不丢最新值；重连后再重选当前值不误触发，真正切换新值时旧值取重连恢复后的最新值。
#[tokio::test]
async fn reconnect_remount_keeps_latest_values_without_replaying_old_changes() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let queried = Arc::new(Mutex::new(None));
    let tables = Arc::new(Mutex::new(Vec::new()));

    let owner = runtime_with(events.clone(), queried.clone(), tables.clone());
    let mut page = owner.test("/matches", Viewer::anonymous()).await.unwrap();
    page.batch([
        (FIELD_SELECT, vec![json!("game"), json!("ak47")]),
        (FIELD_SELECT, vec![json!("match_id"), json!("AK-201")]),
    ])
    .await
    .unwrap();
    let store = snapshot_store(page.html());
    assert_eq!(store["game"], json!("ak47"));
    assert_eq!(store["match_id"], json!("AK-201"));
    events.lock().unwrap().clear();

    // 模拟断线后在全新节点/实例上携带最新快照重连。
    let survivor = runtime_with(events.clone(), queried.clone(), tables);
    let mut restored = page
        .set("field:game", store["game"].clone())
        .set("field:match_id", store["match_id"].clone())
        .remount_on(&survivor, "/matches")
        .await
        .unwrap();
    assert!(
        events.lock().unwrap().is_empty(),
        "remount must not replay previous field changes"
    );
    restored.assert_see("AK47").assert_see("AK-201");
    assert_eq!(snapshot_store(restored.html())["game"], json!("ak47"));
    assert_eq!(snapshot_store(restored.html())["match_id"], json!("AK-201"));

    // 重连后重选当前值 "ak47" 不触发变化回调，也不清空重连保留的 AK-201。
    restored
        .call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert!(
        events.lock().unwrap().is_empty(),
        "re-selecting the remounted value must not fire change callbacks"
    );
    assert_eq!(snapshot_store(restored.html())["match_id"], json!("AK-201"));

    // 重连后真正切到 "rummy"，旧值应为重连恢复的 "ak47" 而非初始值 "teen_patti"。
    restored
        .call(FIELD_SELECT, [json!("game"), json!("rummy")])
        .await
        .unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        vec!["watcher:game:ak47->rummy", "inline:clear_results"]
    );
    assert_eq!(snapshot_store(restored.html())["match_id"], json!(""));
}

/// `$table.*` 命名空间的选择调用仍照常提升给组件处理，且不触发普通 `FormState` 回调、不污染普通表单。
#[tokio::test]
async fn table_namespace_updates_stay_isolated_from_plain_form_callbacks() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let queried = Arc::new(Mutex::new(None));
    let tables = Arc::new(Mutex::new(Vec::new()));
    let runtime = runtime_with(events.clone(), queried, tables.clone());
    let mut page = runtime.test("/matches", Viewer::anonymous()).await.unwrap();

    let reply = page
        .call(FIELD_SELECT, [json!("$table.orders.status"), json!("paid")])
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert!(events.lock().unwrap().is_empty());
    assert_eq!(*tables.lock().unwrap(), vec!["orders.status=\"paid\""]);
    page.assert_see("data-dirty=\"false\"");
}
