//! 命令之外的整页渲染（info 之后、push 送达时重做）panic：只摘除那一个 page，同进程其它 page 照常服务。

use super::{command, feed_runtime, morph_html, next_push, open, until, TOPIC};
use crate::{
    ClientKind, ComponentEvent, EventCtx, RenderSink, LiveComponent, LiveResult, LivecellLimits,
    LivecellRuntime, MountCtx, RenderCtx, RuntimeError, TopicMessage, Viewer,
};

/// 负数消息或 `poison` 事件之后，下一次渲染 panic。
struct Brittle {
    poisoned: bool,
}

impl LiveComponent for Brittle {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe(TOPIC);
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.poisoned = true;
        ctx.skip_render();
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.poisoned |= message.decode::<i64>()? < 0;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        assert!(!self.poisoned, "brittle render panicked");
        sink.buf.push_static("brittle");
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = feed_runtime(LivecellLimits::default());
    runtime
        .page("/brittle", || Brittle { poisoned: false })
        .unwrap();
    runtime
}

async fn feed_still_serves(runtime: &LivecellRuntime, viewer: &Viewer, subscribers: usize) {
    let (mounted, mut socket) = open(runtime, "/feed", viewer).await;
    assert_eq!(
        runtime.publish(TOPIC, "added", 5).await.unwrap(),
        subscribers
    );
    assert!(morph_html(&next_push(&mut socket).await).contains("saw [5]"));
    let show = command(&mounted, ClientKind::Event, "show", mounted.revision);
    runtime.handle(show, viewer).await.unwrap();
}

#[tokio::test]
async fn a_render_panic_after_info_retires_only_that_page() {
    let runtime = runtime();
    let alice = Viewer::authenticated("alice");
    let (brittle, _brittle_socket) = open(&runtime, "/brittle", &alice).await;
    let (_, mut feed_socket) = open(&runtime, "/feed", &alice).await;

    assert_eq!(runtime.publish(TOPIC, "added", -1).await.unwrap(), 2);

    assert!(morph_html(&next_push(&mut feed_socket).await).contains("alice saw [-1]"));
    until(|| runtime.metrics_snapshot().pages == 1).await;
    let show = command(&brittle, ClientKind::Event, "show", brittle.revision);
    assert_eq!(
        runtime.handle(show, &alice).await,
        Err(RuntimeError::PageNotFound)
    );
    drop(feed_socket);
    feed_still_serves(&runtime, &Viewer::authenticated("bob"), 2).await;
}

#[tokio::test]
async fn a_render_panic_while_redoing_a_stale_push_retires_only_that_page() {
    let runtime = runtime();
    let alice = Viewer::authenticated("alice");
    let (brittle, mut socket) = open(&runtime, "/brittle", &alice).await;
    assert_eq!(runtime.publish(TOPIC, "added", 1).await.unwrap(), 1);
    let push = next_push(&mut socket).await;
    assert!(morph_html(&push).contains("brittle"));

    let poison = command(&brittle, ClientKind::Event, "poison", brittle.revision);
    runtime.handle(poison, &alice).await.unwrap();
    let redone = runtime
        .push_response(&socket.session, &socket.page, &alice, &push)
        .await;

    assert!(
        matches!(redone, Err(RuntimeError::Component(_))),
        "{redone:?}"
    );
    assert_eq!(runtime.metrics_snapshot().pages, 0);
    assert_eq!(
        runtime
            .push_response(&socket.session, &socket.page, &alice, &push)
            .await,
        Err(RuntimeError::PageNotFound)
    );
    feed_still_serves(&runtime, &Viewer::authenticated("bob"), 1).await;
}
