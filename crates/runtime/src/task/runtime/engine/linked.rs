use crate::task::entry::Entry;
use crate::task::TaskFuture;
use futures_util::StreamExt;
use std::future::pending;
use std::sync::Arc;

pub(super) fn wait_linked(entry: Arc<Entry>) -> TaskFuture<'static, Option<Arc<Entry>>> {
    Box::pin(async move {
        let linked = entry.linked_cancellation()?;
        loop {
            let changed = entry.changed.notified();
            if entry.is_terminal() {
                return None;
            }
            tokio::select! {
                _ = linked.cancelled() => return Some(entry),
                _ = changed => {},
            }
        }
    })
}

pub(super) async fn next_linked(
    linked: &mut futures_util::stream::FuturesUnordered<TaskFuture<'static, Option<Arc<Entry>>>>,
) -> Option<Arc<Entry>> {
    if linked.is_empty() {
        pending().await
    } else {
        linked
            .next()
            .await
            .expect("linked cancellation set is non-empty")
    }
}
