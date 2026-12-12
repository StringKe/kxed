//! 站内信到 Fly 显示内容的投影、游标校验，以及在线推送经过时只刷新收件人自己打开着的页面。

use super::{cursor_query, refresh, shown};
use kxed_core::plugin::AppState;
use kxed_core::Uid;
use kxed_livecell::fly::ResourceErrorKind;
use kxed_livecell::{
    LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx, RenderSink, Text, Viewer,
};
use kxed_plugins::notify::DatabaseNotification;
use serde_json::json;
use std::time::SystemTime;

mod lifecycle;

fn stored(name: &str, body: serde_json::Value) -> DatabaseNotification {
    let row = json!({
        "id": "0199c2f0a1b27c3e",
        "name": name,
        "body": body,
        "read_at": null,
        "created_at": "1970-01-01T00:00:00Z",
    });
    serde_json::from_value(row).expect("a stored notification")
}

#[test]
fn the_body_keys_title_body_and_url_become_the_shown_notification() {
    let full = shown(stored(
        "invoice_paid",
        json!({"title": "Invoice paid", "body": "Invoice 7 was paid", "url": "/t/acme/orders/7", "invoice": 7}),
    ));
    assert_eq!(full.title, Text::plain("Invoice paid"));
    assert_eq!(full.body, Some(Text::plain("Invoice 7 was paid")));
    assert_eq!(full.url.as_deref(), Some("/t/acme/orders/7"));
    assert_eq!(full.created_at, SystemTime::UNIX_EPOCH);
    assert!(full.read_at.is_none());

    let bare = shown(stored("invoice_paid", json!({"invoice": 7, "title": 3})));
    assert_eq!(
        bare.title,
        Text::plain("invoice_paid"),
        "a missing or non-text title falls back to the name"
    );
    assert_eq!((bare.body, bare.url), (None, None));
}

/// 目录 key 优先于同名字面文案，原样交给 Fly 按页面语言翻译。
#[test]
fn title_key_and_body_key_become_catalog_messages() {
    let keyed = shown(stored(
        "welcome",
        json!({"title_key": "welcome-title", "title": "Welcome", "body_key": "welcome-body"}),
    ));
    assert_eq!(keyed.title, Text::msg("welcome-title"));
    assert_eq!(keyed.body, Some(Text::msg("welcome-body")));
}

#[test]
fn only_a_base64url_cursor_reaches_the_inbox_query() {
    let first = cursor_query(None, 20).expect("first page");
    assert_eq!((first.limit(), first.after().is_none()), (20, true));
    assert!(cursor_query(Some("WyIwMTk5Il0"), 20)
        .expect("next page")
        .after()
        .is_some());
    for forged in ["", "a b", "a&limit=100", "../x"] {
        let error = cursor_query(Some(forged), 20).unwrap_err();
        assert_eq!(error.kind(), ResourceErrorKind::Invalid, "{forged:?}");
    }
}

struct Bell;

impl LiveComponent for Bell {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("private:kxed.notifications.user:alice");
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_text("bell");
    }
}

#[tokio::test]
async fn a_push_refreshes_only_the_recipients_open_pages() {
    let runtime = LivecellRuntime::default();
    runtime.page("/bell", || Bell).unwrap();
    let alice = Viewer::authenticated("alice").with_guard("user");
    runtime.mount("/bell", None, alice).await.unwrap();
    let state = AppState::with_framework_state(runtime).unwrap();

    assert_eq!(refresh(&state, &Uid::of("user", "alice"), "n1").await, 1);
    assert_eq!(refresh(&state, &Uid::of("user", "bob"), "n2").await, 0);
    assert_eq!(refresh(&state, &Uid::of("staff", "alice"), "n3").await, 0);
    assert_eq!(refresh(&state, &Uid::from("alice"), "n4").await, 0);
    let commands = AppState::default();
    assert_eq!(refresh(&commands, &Uid::of("user", "alice"), "n5").await, 0);
}
