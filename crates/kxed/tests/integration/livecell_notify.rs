//! 照 LIVECELL 第 10 节的写法：handler 与 Task 里写 `ctx.livecell()?.notify(uid, ..).await?`，
//! 登录用户的页面收到通知；寻址错误经 `?` 成为 `AppErr`，与浏览器拿到的 Livecell 响应同一状态码。

use crate::livecell_fanout::recipient::{notification_html, signed_in_at};
use crate::support::http;
use kxed::identity::GuardName;
use kxed::net::Uid;
use kxed::plugins::livecell::{Html, LiveComponent, LivecellPlugin, RenderCtx};
use kxed::prelude::*;

struct Inbox;

impl LiveComponent for Inbox {
    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("inbox")
    }
}

/// 应用声明 guard 时用的同一个名字；Task 里没有请求身份，按它和账户 id 拼出收件人。
fn guard() -> GuardName {
    GuardName::new("user").expect("a valid guard name")
}

#[derive(Serialize, Deserialize)]
struct ExportFinished {
    user: String,
}

#[task]
impl NormalTask for ExportFinished {
    async fn run(self, ctx: &TaskCtx) -> Result<usize, AppErr> {
        let written = ctx
            .livecell()?
            .notify(Uid::of(&guard(), &self.user), "success", "Export ready")
            .await?;
        Ok(written)
    }
}

async fn saved(ctx: AppCtx, Path(user): Path<String>) -> Result<String, AppErr> {
    let written = ctx
        .livecell()?
        .notify(Uid::of(&guard(), &user), "info", "Saved")
        .await?;
    Ok(written.to_string())
}

async fn unaddressed(ctx: AppCtx) -> Result<String, AppErr> {
    ctx.livecell()?.notify("alice", "info", "Saved").await?;
    Ok("unreachable".to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handlers_and_tasks_notify_a_signed_in_user_with_question_mark() {
    let plugin = LivecellPlugin::new().page("/inbox", || Inbox).unwrap();
    let runtime = plugin.runtime();
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(plugin)
        .routes(|router| {
            router.post("/saved/{user}", saved);
            router.post("/unaddressed", unaddressed);
        })
        .start()
        .await
        .expect("start");
    let mut page = signed_in_at(&runtime, "/inbox").await;

    let response = http(running.http, "POST", "/saved/alice", None).await;
    assert_eq!((response.status, response.body.as_str()), (200, "1"));
    assert!(notification_html(&mut page).await.contains("Saved"));

    let task = running
        .submit(ExportFinished {
            user: "alice".to_string(),
        })
        .await
        .expect("submit");
    assert_eq!(task.output().await.expect("Task output"), 1);
    assert!(notification_html(&mut page).await.contains("Export ready"));

    let nobody = http(running.http, "POST", "/saved/bob", None).await;
    assert_eq!((nobody.status, nobody.body.as_str()), (200, "0"));
    let rejected = http(running.http, "POST", "/unaddressed", None).await;
    assert_eq!(rejected.status, 400, "{}", rejected.body);
    running.shutdown().await.expect("shutdown");
}
