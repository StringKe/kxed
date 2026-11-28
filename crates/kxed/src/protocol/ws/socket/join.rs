//! 订阅与退订：加入 topic，relay 只接受已订阅 topic 上的事件。

use super::dispatch::failure;
use super::frames::{Reply, Subscribe, Unsubscribe};
use super::Conn;

pub(super) async fn subscribe(conn: &Conn, request: Subscribe) -> Reply {
    let Subscribe {
        topic,
        reference,
        resume,
        ..
    } = request;
    let had = conn.is_joined(&topic);
    if let Err(error) = conn.subscribe(&topic).await {
        if !had {
            conn.unsubscribe(&topic);
        }
        return failure(reference, Some(topic), &error, "subscribe_failed");
    }
    Reply::joined(reference, topic, None, resume)
}

pub(super) fn unsubscribe(conn: &Conn, request: Unsubscribe) -> Reply {
    let Unsubscribe { topic, reference } = request;
    conn.unsubscribe(&topic);
    Reply::ok(reference, Some(topic), None)
}
