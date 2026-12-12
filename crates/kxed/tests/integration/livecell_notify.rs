//! 照 LIVECELL 第 10 节的写法：handler 与 Task 里写 `ctx.livecell()?.notify(uid, notice).await?`，guard 取 `ctx.default_guard()?`，登录用户的页面收到纯文案与 SDUI 富通知；裸连接 uid 与站内信 `ctx.notify` 一样返回 400 `notify_invalid_request`。

use crate::livecell_fanout::recipient::{notification_html, signed_in_at};
use crate::support::http;
use kxed::net::Uid;
use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::livecell::sdui::Notification;
use kxed::plugins::livecell::{LiveComponent, LivecellPlugin, RenderCtx, RenderSink};
use kxed::prelude::*;

struct Inbox;

impl LiveComponent for Inbox {
    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_text("inbox");
    }
}

#[derive(Serialize, Deserialize)]
struct ExportFinished {
    user: String,
}

#[task]
impl NormalTask for ExportFinished {
    async fn run(self, ctx: &TaskCtx) -> Result<usize, AppErr> {
        let to = Uid::of(&ctx.default_guard()?, &self.user);
        let finished = Notification::success("Export ready").body("3 files");
        let written = ctx.livecell()?.notify(to, &finished).await?;
        Ok(written)
    }
}

async fn saved(ctx: AppCtx, Path(user): Path<String>) -> Result<String, AppErr> {
    let to = Uid::of(&ctx.default_guard()?, &user);
    let written = ctx.livecell()?.notify(to, ("info", "Saved")).await?;
    Ok(written.to_string())
}

async fn unaddressed(ctx: AppCtx) -> Result<String, AppErr> {
    let written = ctx.livecell()?.notify("alice", ("info", "Saved")).await?;
    Ok(written.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handlers_and_tasks_notify_a_signed_in_user_with_question_mark() {
    let plugin = LivecellPlugin::new().page("/inbox", || Inbox).unwrap();
    let runtime = plugin.runtime();
    let config = crate::ephemeral::config()
        .with_override("auth.default_policy", kxed::serde_json::json!("anonymous"))
        .expect("anonymous routes");
    let running = App::new()
        .config(config)
        .plugin(AuthPlugin::new())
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
    let rich = notification_html(&mut page).await;
    assert!(
        rich.contains("Export ready") && rich.contains("3 files"),
        "{rich}"
    );

    let nobody = http(running.http, "POST", "/saved/bob", None).await;
    assert_eq!((nobody.status, nobody.body.as_str()), (200, "0"));
    let bare = http(running.http, "POST", "/unaddressed", None).await;
    assert_eq!(bare.status, 400, "{}", bare.body);
    let rejected: kxed::serde_json::Value =
        kxed::serde_json::from_str(&bare.body).expect("a coded error body");
    assert_eq!(rejected["error"], "notify_invalid_request", "{rejected}");
    assert!(
        rejected["message"]
            .as_str()
            .is_some_and(|message| message.contains("has no guard")),
        "{rejected}"
    );
    running.shutdown().await.expect("shutdown");
}
