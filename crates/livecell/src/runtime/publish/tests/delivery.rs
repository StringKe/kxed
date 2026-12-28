//! info 之后的投递：按各自 viewer 渲染、revision 不动、过时渲染在送达时重做、未实现 info 不渲染、超限拒绝与集群扇出只交消息。

use super::super::super::ClusterRelay;
use super::super::{MAX_TOPIC_MESSAGE_BYTES, TopicMessage};
use super::{TOPIC, command, feed_runtime, morph_html, next_push, open};
use crate::{ClientKind, Effect, LivecellLimits, RuntimeError, Viewer};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn each_subscriber_renders_the_message_for_its_own_viewer_without_moving_revision() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let bob = Viewer::authenticated("bob");
    let (alice_page, mut alice_socket) = open(&runtime, "/feed", &alice).await;
    let (_, mut bob_socket) = open(&runtime, "/feed", &bob).await;

    assert_eq!(runtime.publish(TOPIC, "added", 7).await.unwrap(), 2);

    let alice_push = next_push(&mut alice_socket).await;
    assert!(morph_html(&alice_push).contains("alice saw [7]"));
    let bob_html = morph_html(&next_push(&mut bob_socket).await);
    assert!(bob_html.contains("bob saw [7]") && !bob_html.contains("alice"));
    let response = runtime
        .push_response(
            &alice_socket.session,
            &alice_socket.page,
            &alice,
            &alice_push,
        )
        .await
        .unwrap();
    assert_eq!(response.revision, alice_page.revision);
}

#[tokio::test]
async fn a_command_between_render_and_delivery_makes_the_push_render_the_current_state() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let (mounted, mut socket) = open(&runtime, "/feed", &alice).await;
    runtime.publish(TOPIC, "added", 4).await.unwrap();
    let push = next_push(&mut socket).await;
    assert!(morph_html(&push).contains("alice saw [4]"));

    let quiet = command(&mounted, ClientKind::Event, "quiet", mounted.revision);
    runtime.handle(quiet, &alice).await.unwrap();
    let response = runtime
        .push_response(&socket.session, &socket.page, &alice, &push)
        .await
        .unwrap();

    assert_eq!(response.revision, mounted.revision + 1);
    assert!(
        matches!(&response.effects[0], Effect::Morph { html, .. } if html.contains("alice saw [4, 0]"))
    );
}

#[tokio::test]
async fn info_append_patch_and_notification_keep_their_rendered_assets() {
    let runtime = feed_runtime(LivecellLimits {
        max_assets_per_response: 2,
        ..LivecellLimits::default()
    });
    runtime.set_notification_renderer(crate::NotificationRenderer::new(|_, sink| {
        sink.push_asset(crate::ViewAsset::StyleSheet {
            href: "/notice.css".to_owned(),
            integrity: None,
        });
        sink.buf.push_static("<p>done</p>");
    }));
    let viewer = Viewer::authenticated("alice");
    let (_, mut socket) = open(&runtime, "/feed", &viewer).await;
    assert_eq!(runtime.publish(TOPIC, "patch", 1).await.unwrap(), 1);
    for (target, key) in [
        ("log", "style:remote:/log.css"),
        ("region", "style:remote:/region.css"),
        ("livecell-notifications", "style:remote:/notice.css"),
    ] {
        let push = next_push(&mut socket).await;
        let response = runtime
            .push_response(&socket.session, &socket.page, &viewer, &push)
            .await
            .unwrap();
        assert!(matches!(&response.effects[..],
            [Effect::Append {target: id, ..} | Effect::Morph {target: id, ..}] if id == target
        ));
        assert!(
            response.assets.iter().any(|asset| asset.key() == key),
            "{response:?}"
        );
    }
}

#[tokio::test]
async fn a_page_without_info_ignores_the_message() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let (mounted, mut socket) = open(&runtime, "/silent", &alice).await;

    assert_eq!(runtime.publish(TOPIC, "added", 1).await.unwrap(), 1);
    let after = command(&mounted, ClientKind::Event, "noop", mounted.revision);
    runtime.handle(after, &alice).await.unwrap();

    assert!(
        socket.receiver.try_recv().is_err(),
        "a page without info must not be re-rendered"
    );
}

#[tokio::test]
async fn an_oversized_message_is_rejected_before_any_delivery() {
    let runtime = feed_runtime(LivecellLimits::default());
    let payload = "x".repeat(MAX_TOPIC_MESSAGE_BYTES);
    assert_eq!(
        runtime.publish(TOPIC, "added", payload).await,
        Err(RuntimeError::ResourceLimit {
            resource: "topic message bytes",
            limit: MAX_TOPIC_MESSAGE_BYTES,
        })
    );
}

#[tokio::test]
async fn publish_hands_the_message_to_the_cluster_and_relayed_messages_stay_local() {
    let runtime = feed_runtime(LivecellLimits::default());
    let relayed = Arc::new(Mutex::new(Vec::new()));
    runtime.set_cluster_relay(ClusterRelay::new(|_| {}).with_publish({
        let relayed = relayed.clone();
        move |message: &TopicMessage| relayed.lock().unwrap().push(message.clone())
    }));

    assert_eq!(runtime.publish(TOPIC, "added", 2).await.unwrap(), 0);
    let inbound = TopicMessage::new(TOPIC, "added", json!(3));
    assert_eq!(runtime.publish_relayed(inbound).unwrap(), 0);

    assert_eq!(
        *relayed.lock().unwrap(),
        vec![TopicMessage::new(TOPIC, "added", json!(2))]
    );
}

#[tokio::test]
async fn event_ctx_publish_delivers_after_lock_release_to_self_other_pages_and_relay() {
    let runtime = feed_runtime(LivecellLimits::default());
    let relayed = Arc::new(Mutex::new(Vec::new()));
    runtime.set_cluster_relay(ClusterRelay::new(|_| {}).with_publish({
        let relayed = relayed.clone();
        move |message: &TopicMessage| relayed.lock().unwrap().push(message.clone())
    }));
    let alice = Viewer::authenticated("alice");
    let bob = Viewer::authenticated("bob");
    let (alice_page, mut alice_socket) = open(&runtime, "/feed", &alice).await;
    let (_, mut bob_socket) = open(&runtime, "/feed", &bob).await;

    let response = runtime
        .handle(
            command(
                &alice_page,
                ClientKind::Event,
                "ctx_publish",
                alice_page.revision,
            ),
            &alice,
        )
        .await
        .unwrap();
    assert!(response.error.is_none(), "{response:?}");

    assert!(morph_html(&next_push(&mut bob_socket).await).contains("bob saw [42]"));
    assert!(morph_html(&next_push(&mut alice_socket).await).contains("alice saw [42]"));
    assert_eq!(
        *relayed.lock().unwrap(),
        vec![TopicMessage::new(TOPIC, "added", json!(42))]
    );
}

#[tokio::test]
async fn event_ctx_publish_is_dropped_when_event_fails() {
    let runtime = feed_runtime(LivecellLimits::default());
    let relayed = Arc::new(Mutex::new(Vec::new()));
    runtime.set_cluster_relay(ClusterRelay::new(|_| {}).with_publish({
        let relayed = relayed.clone();
        move |message: &TopicMessage| relayed.lock().unwrap().push(message.clone())
    }));
    let alice = Viewer::authenticated("alice");
    let bob = Viewer::authenticated("bob");
    let (alice_page, mut alice_socket) = open(&runtime, "/feed", &alice).await;
    let (bob_page, mut bob_socket) = open(&runtime, "/feed", &bob).await;

    let response = runtime
        .handle(
            command(
                &alice_page,
                ClientKind::Event,
                "ctx_publish_fail",
                alice_page.revision,
            ),
            &alice,
        )
        .await
        .unwrap();
    assert!(response.error.is_some(), "{response:?}");

    // 跑一次无关事件让任何误派发的后台任务都有机会调度，确认没有任何投递。
    runtime
        .handle(
            command(&bob_page, ClientKind::Event, "show", bob_page.revision),
            &bob,
        )
        .await
        .unwrap();

    assert!(bob_socket.receiver.try_recv().is_err());
    assert!(alice_socket.receiver.try_recv().is_err());
    assert!(relayed.lock().unwrap().is_empty());
}
