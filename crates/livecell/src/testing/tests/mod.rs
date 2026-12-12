use crate::{
    ComponentEvent, ComponentOperation, ConnectOutcome, Effect, EventCtx, LiveComponent, LiveError,
    LiveResult, LivecellRuntime, MountCtx, MountError, MountReason, QueryCtx, RenderCtx,
    RenderSink, TopicMessage, Viewer,
};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::sync::{Arc, Mutex};

mod wire;

#[derive(Default)]
struct Counter {
    name: String,
    count: u64,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.name = "nobody".to_owned();
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match (event.target.as_str(), event.operation) {
            ("name", ComponentOperation::Update { value }) => {
                self.name = value.as_str().unwrap_or_default().to_owned();
            }
            ("increment", ComponentOperation::Call { .. }) => self.count += 1,
            ("save", ComponentOperation::Call { params, .. }) => {
                if !params.is_empty() {
                    return Err(LiveError::invalid("a form submit carries no params"));
                }
                if self.name == "nobody" {
                    ctx.effect(Effect::Validation {
                        errors: json!({ "name": ["required"] }),
                    });
                } else {
                    ctx.dispatch("saved", [json!(self.name)]);
                }
            }
            ("finish", ComponentOperation::Call { .. }) => {
                ctx.dispatch("finished", [json!(self.count)]);
                ctx.effect(Effect::Redirect {
                    url: "/done".to_owned(),
                });
            }
            _ => return Err(LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<p>");
        sink.buf.push_escaped(&self.name);
        sink.buf.push_static(" counted ");
        sink.buf.push_u64(self.count);
        sink.buf.push_static("</p>");
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.page("/counter", Counter::default).unwrap();
    runtime
}

/// 驱动维护 revision 与事件 id：连续两次调用都被接受，HTML 跟着整页重渲染更新。
#[tokio::test]
async fn live_test_drives_updates_and_calls_through_the_wire_path() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    page.assert_see("nobody counted 0");
    page.set("name", "Ada").call("increment", []).await.unwrap();
    page.call("increment", []).await.unwrap();
    page.assert_see("Ada counted 2")
        .assert_dont_see("nobody")
        .assert_no_errors();
    page.call("finish", []).await.unwrap();
    page.assert_redirect("/done").assert_dispatched("finished");
}

/// `submit` 先送出 `set` 攒下的字段值再不带参数调用动作：字段缺失时校验失败，补上之后同一动作通过。
#[tokio::test]
async fn submit_sends_the_set_fields_before_the_action() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    page.submit("save").await.unwrap();
    page.assert_has_errors();
    page.set("name", "Ada").submit("save").await.unwrap();
    page.assert_no_errors().assert_dispatched("saved");
}

/// `resend` 用同一事件 id 重发上一条命令，服务端回放回执，动作只执行一次。
#[tokio::test]
async fn resend_replays_the_receipt_without_running_the_action_twice() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    page.call("increment", []).await.unwrap();
    page.resend().await.unwrap();
    page.call("increment", []).await.unwrap();
    page.assert_see("nobody counted 2");
}

/// 组件拒绝的动作在响应的 `error` 里，页面保持原状。
#[tokio::test]
async fn a_rejected_call_reports_the_command_error() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let response = page.call("explode", []).await.unwrap();
    assert!(response.error.is_some(), "{response:?}");
    page.assert_see("nobody counted 0");
}

#[derive(Default)]
struct Loading {
    total: Option<String>,
}

impl LiveComponent for Loading {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.load_async("total", async {
            tokio::task::yield_now().await;
            "7".to_owned()
        });
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.total = Some(message.decode()?);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("total=");
        sink.buf
            .push_escaped(self.total.as_deref().unwrap_or("loading"));
    }
}

/// `wait_loaded` 返回时 `load_async` 的结果已经交给 `info`，`html()` 是渲染后的页面。
#[tokio::test]
async fn wait_loaded_renders_the_async_load_results_into_the_html() {
    let runtime = LivecellRuntime::default();
    runtime.page("/loading", Loading::default).unwrap();
    let mut page = runtime.test("/loading", Viewer::anonymous()).await.unwrap();
    page.assert_see("total=loading");
    page.wait_loaded(EVENT_LIMIT)
        .await
        .assert_see("total=7")
        .assert_dont_see("loading");
}

/// mount 被拒时 `test` 返回 `MountError`，不构造驱动。
#[tokio::test]
async fn testing_an_unknown_path_returns_the_mount_error() {
    let runtime = runtime();
    let missing = runtime.test("/missing", Viewer::anonymous()).await.err();
    assert_eq!(missing, Some(MountError::NotFound));
}

/// `batch` 把多条调用放进同一条命令：revision 只前进一次，先落的字段更新对同批调用可见。
#[tokio::test]
async fn batch_runs_several_calls_in_one_command() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let first = page
        .batch([("increment", vec![]), ("increment", vec![])])
        .await
        .unwrap()
        .revision;
    assert_eq!(first, 1);
    let second = page
        .set("name", "Ada")
        .batch([("increment", vec![])])
        .await
        .unwrap()
        .revision;
    assert_eq!(second, 2);
    page.assert_see("Ada counted 3");
}

#[derive(Default)]
struct Lookup {
    name: String,
}

impl LiveComponent for Lookup {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match (event.target.as_str(), event.operation) {
            ("name", ComponentOperation::Update { value }) => {
                self.name = value.as_str().unwrap_or_default().to_owned();
            }
            _ => return Err(LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    async fn query(&self, event: ComponentEvent, ctx: &mut QueryCtx<'_>) -> LiveResult {
        if event.target != "read" {
            return Err(LiveError::not_found("unknown query"));
        }
        ctx.return_value(json!(7));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("lookup ");
        sink.buf.push_escaped(&self.name);
    }
}

/// `query` 走只读查询路径：返回值在 `returns` 里，被拒的查询是 `RuntimeError::Component`。
#[tokio::test]
async fn query_uses_the_read_only_path() {
    let runtime = LivecellRuntime::default();
    runtime.page("/lookup", Lookup::default).unwrap();
    let mut page = runtime.test("/lookup", Viewer::anonymous()).await.unwrap();
    assert_eq!(page.query("read", []).await.unwrap().returns, [json!(7)]);
    let refused = page.query("write", []).await.err();
    assert!(
        matches!(refused, Some(crate::RuntimeError::Component(_))),
        "{refused:?}"
    );
}

#[derive(Default)]
struct Done {
    name: String,
}

impl LiveComponent for Done {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match (event.target.as_str(), event.operation) {
            ("name", ComponentOperation::Update { value }) => {
                self.name = value.as_str().unwrap_or_default().to_owned();
            }
            _ => return Err(LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("done page ");
        sink.buf.push_escaped(&self.name);
    }
}

/// 导航命令换到目标页面，驱动随之换掉 HTML 与 page token，下一条命令落在新页面上。
#[tokio::test]
async fn navigate_moves_the_driver_to_the_target_page() {
    let runtime = runtime();
    runtime.page("/done", Done::default).unwrap();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let moved = page.navigate("/done").await.unwrap().page.clone();
    page.assert_see("done page").assert_dont_see("counted");
    let after = page.call("increment", []).await.unwrap();
    assert_eq!(after.page, moved);
}

#[derive(Default)]
struct Tracked {
    reasons: Arc<Mutex<Vec<MountReason>>>,
}

impl LiveComponent for Tracked {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.reasons.lock().unwrap().push(ctx.reason());
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("tracked");
    }
}

/// 两个 runtime 共用一个 mount 记录，代表两个进程看到同一份页面状态。
fn tracked(runtime: &LivecellRuntime, reasons: &Arc<Mutex<Vec<MountReason>>>) {
    let reasons = reasons.clone();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/tracked", move || Tracked {
            reasons: reasons.clone(),
        })
        .unwrap();
}

/// `remount_on` 把攒下的快照重放到另一个进程，返回的驱动带着新页面的凭据。
#[tokio::test]
async fn remount_on_replays_the_snapshot_in_another_process() {
    let owner_reasons = Arc::new(Mutex::new(Vec::new()));
    let owner = LivecellRuntime::default();
    tracked(&owner, &owner_reasons);
    let mut page = owner.test("/tracked", Viewer::anonymous()).await.unwrap();
    page.set("field:title", "kept");

    let survivor_reasons = Arc::new(Mutex::new(Vec::new()));
    let survivor = LivecellRuntime::default();
    tracked(&survivor, &survivor_reasons);
    let remounted = page.remount_on(&survivor, "/tracked").await.unwrap();
    assert_eq!(remounted.restored(), 1);
    assert!(
        remounted.html().contains("\"title\":\"kept\""),
        "{}",
        remounted.html()
    );
    // 新进程不持有原 session，可能先按请求携带的 session 建一次再签发新 session，两次都是 Remount。
    let survivor_mounts = survivor_reasons.lock().unwrap().clone();
    assert!(!survivor_mounts.is_empty(), "the survivor mounted the page");
    assert!(
        survivor_mounts
            .iter()
            .all(|reason| *reason == MountReason::Remount),
        "{survivor_mounts:?}"
    );
    assert_eq!(*owner_reasons.lock().unwrap(), [MountReason::Initial]);
}

/// 重挂失败时快照留在驱动里：恢复能力打开后同一次重试把输入放回页面。
#[tokio::test]
async fn a_failed_remount_keeps_the_snapshot_for_the_retry() {
    let reasons = Arc::new(Mutex::new(Vec::new()));
    let owner = LivecellRuntime::default();
    tracked(&owner, &reasons);
    let mut page = owner.test("/tracked", Viewer::anonymous()).await.unwrap();
    page.set("field:title", "typed");

    let survivor = LivecellRuntime::default();
    tracked(&survivor, &reasons);
    survivor.set_recovery_enabled(false);
    assert!(page.remount_on(&survivor, "/tracked").await.is_err());
    survivor.set_recovery_enabled(true);
    let remounted = page.remount_on(&survivor, "/tracked").await.unwrap();
    assert_eq!(remounted.restored(), 1);
}

/// `connect` 为活着的页面建立推送连接。
#[tokio::test]
async fn connect_attaches_the_live_page() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let outcome = page.connect().await.unwrap();
    assert!(
        matches!(outcome, ConnectOutcome::Attached(_)),
        "{outcome:?}"
    );
}
