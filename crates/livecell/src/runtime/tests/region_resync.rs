//! 局部更新绕过整页渲染之后，下一次整页渲染要把页面完整对齐一次，不能因为与更早那次渲染相同就什么都不发。

use super::*;
use kxed_view::prelude::*;
use serde_json::json;

const TOPIC: &str = "public:region-resync";

/// `open` 只局部更新卡片，`close` 走整页渲染；`snapshot` 决定整页走哪一条 Diff。
struct Card {
    open: bool,
    snapshot: bool,
}

impl Card {
    fn view(&self) -> impl View + 'static {
        let text = if self.open { "open" } else { "closed" };
        view! { <div id="lc-card" data-livecell-id="card">{text}</div> }
    }
}

impl LiveComponent for Card {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe(TOPIC);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        self.open = event.target == "open";
        match event.target.as_str() {
            "open" => ctx.patch("card", self.view()),
            "reject" => ctx.add_error("name", "required"),
            _ => {}
        }
        Ok(())
    }

    async fn info(
        &mut self,
        _message: &crate::TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.open = true;
        ctx.patch("card", self.view());
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        self.view()
    }

    fn snapshot(&self, _ctx: RenderCtx<'_>) -> Option<crate::BlockSnapshot> {
        self.snapshot.then(|| self.view().snapshot())
    }
}

fn runtime(snapshot: bool) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/card", move || Card {
            open: false,
            snapshot,
        })
        .unwrap();
    runtime
}

fn command(page: &MountedPage, method: &str, revision: u64) -> ClientMessage {
    let mut message = support::message(page);
    message.event_id = format!("{method}-{revision}");
    message.revision = revision;
    message.target = method.to_owned();
    message.calls[0].method = method.to_owned();
    message
}

fn closes_the_page(effects: &[Effect], page: &str) -> bool {
    matches!(effects.first(), Some(Effect::Morph { target, html }) if target == page && html.contains("closed"))
}

#[tokio::test]
async fn a_full_render_after_a_region_patch_sends_the_whole_page_once() {
    for snapshot in [false, true] {
        for next in ["close", "reject"] {
            let runtime = runtime(snapshot);
            let viewer = Viewer::anonymous();
            let page = runtime.mount("/card", None, viewer.clone()).await.unwrap();
            let opened = runtime
                .handle(command(&page, "open", 0), &viewer)
                .await
                .unwrap();
            assert!(
                matches!(&opened.effects[..], [Effect::Morph { target, .. }] if target == "card")
            );
            let closed = runtime
                .handle(command(&page, next, 1), &viewer)
                .await
                .unwrap();
            assert!(
                closes_the_page(&closed.effects, &page.page),
                "{snapshot} {next}: {:?}",
                closed.effects
            );
        }
    }
}

#[tokio::test]
async fn a_pushed_region_is_undone_by_the_next_full_render() {
    for broadcast in [false, true] {
        let runtime = runtime(false);
        let viewer = Viewer::anonymous();
        let page = runtime.mount("/card", None, viewer.clone()).await.unwrap();
        let mut connect = command(&page, "connect", 0);
        connect.kind = ClientKind::Connect;
        connect.calls.clear();
        let mut socket = connection::connect_attached(&runtime, connect, &viewer).await;
        if broadcast {
            let html = "<div id=\"lc-card\" data-livecell-id=\"card\">open</div>";
            runtime
                .realtime(TOPIC, "card", crate::PreEscaped(html))
                .await
                .unwrap();
        } else {
            runtime.publish(TOPIC, "open", json!({})).await.unwrap();
        }
        let push = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.receiver.recv())
            .await
            .unwrap()
            .unwrap();
        let pushed = runtime
            .push_response(&socket.session, &socket.page, &viewer, &push)
            .await
            .unwrap();
        assert!(matches!(&pushed.effects[..], [Effect::Morph { target, .. }] if target == "card"));

        let closed = runtime
            .handle(command(&page, "close", pushed.revision), &viewer)
            .await
            .unwrap();
        assert!(
            closes_the_page(&closed.effects, &page.page),
            "{broadcast}: {:?}",
            closed.effects
        );
        let quiet = runtime
            .handle(command(&page, "close", closed.revision), &viewer)
            .await
            .unwrap();
        assert!(quiet.effects.is_empty(), "{:?}", quiet.effects);
    }
}
