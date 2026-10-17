//! info 之后的投递：按各自 viewer 渲染、revision 不动、过时渲染在送达时重做、未实现 info 不渲染、
//! 超限拒绝与集群扇出只交消息。

use super::super::super::ClusterRelay;
use super::super::{TopicMessage, MAX_TOPIC_MESSAGE_BYTES};
use super::{command, feed_runtime, morph_html, next_push, open, TOPIC};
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
