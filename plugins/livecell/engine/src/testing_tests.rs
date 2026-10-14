use crate::{
    ComponentEvent, ComponentOperation, Effect, EventContext, Html, LiveComponent, LiveError,
    LiveResult, LivecellRuntime, MountContext, MountError, RenderContext, Viewer,
};
use serde_json::json;

#[derive(Default)]
struct Counter {
    name: String,
    count: u64,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, _context: &mut MountContext<'_>) -> LiveResult {
        self.name = "nobody".to_owned();
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        match (event.target.as_str(), event.operation) {
            ("name", ComponentOperation::Update { value }) => {
                self.name = value.as_str().unwrap_or_default().to_owned();
            }
            ("increment", ComponentOperation::Call { .. }) => self.count += 1,
            ("finish", ComponentOperation::Call { .. }) => {
                context.dispatch("finished", [json!(self.count)]);
                context.effect(Effect::Redirect {
                    url: "/done".to_owned(),
                });
            }
            _ => return Err(LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw(format!("<p>{} counted {}</p>", self.name, self.count))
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

/// 组件拒绝的动作在响应的 `error` 里，页面保持原状。
#[tokio::test]
async fn a_rejected_call_reports_the_command_error() {
    let runtime = runtime();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let response = page.call("explode", []).await.unwrap();
    assert!(response.error.is_some(), "{response:?}");
    page.assert_see("nobody counted 0");
}

/// mount 被拒时 `test` 返回 `MountError`，不构造驱动。
#[tokio::test]
async fn testing_an_unknown_path_returns_the_mount_error() {
    let runtime = runtime();
    let missing = runtime.test("/missing", Viewer::anonymous()).await.err();
    assert_eq!(missing, Some(MountError::NotFound));
}
