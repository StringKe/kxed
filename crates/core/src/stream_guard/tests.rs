use super::{Guarded, GuardedStream, StreamEnd, REVALIDATE_INTERVAL, UNAVAILABLE_GRACE_CHECKS};
use crate::access::IdentityRevalidation;
use crate::plugin::AppState;
use crate::{AppCtx, GuardName, HttpDrainSignal, Identity, RequestContext};
use futures_util::StreamExt;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const VALID: u8 = 0;
const REVOKED: u8 = 1;
const DOWN: u8 = 2;

fn signed_in(state: &AppState) -> AppCtx {
    let request = RequestContext::new("request", state.clone());
    let identity = Identity::new(GuardName::new("user").unwrap(), "ann", "session")
        .unwrap()
        .with_auth_session("s-1")
        .unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

fn store(verdict: &Arc<AtomicU8>) -> AppState {
    let state = AppState::default();
    let verdict = Arc::clone(verdict);
    let revalidation = IdentityRevalidation::new(move |_, _| {
        let now = verdict.load(Ordering::SeqCst);
        async move {
            match now {
                VALID => Some(true),
                REVOKED => Some(false),
                _ => None,
            }
        }
    });
    state.insert("test", revalidation).unwrap();
    state
}

fn end<T>(item: Option<Guarded<T>>) -> StreamEnd {
    match item {
        Some(Guarded::End(end)) => end,
        Some(Guarded::Item(_)) => panic!("expected the stream to end, got an item"),
        None => panic!("expected an end reason, the stream just finished"),
    }
}

#[tokio::test]
async fn an_unguarded_stream_passes_items_and_finishes_without_an_end_reason() {
    let ctx = AppCtx::with_request(RequestContext::new("request", AppState::default()));
    let items: Vec<_> = GuardedStream::new(&ctx, futures_util::stream::iter([1, 2]))
        .collect()
        .await;
    assert!(matches!(
        items.as_slice(),
        [Guarded::Item(1), Guarded::Item(2)]
    ));
}

#[tokio::test]
async fn drain_ends_an_idle_stream_with_a_reason_and_nothing_after() {
    let state = AppState::default();
    let token = CancellationToken::new();
    state
        .insert("test", HttpDrainSignal(token.clone()))
        .unwrap();
    let ctx = AppCtx::with_request(RequestContext::new("request", state));
    let mut guarded = GuardedStream::new(&ctx, futures_util::stream::pending::<u8>());
    token.cancel();
    assert_eq!(end(guarded.next().await), StreamEnd::Drained);
    assert_eq!(StreamEnd::Drained.error().code(), Some("unavailable"));
    assert!(guarded.next().await.is_none());
}

/// 没有元素的流也在一个复查间隔内发现撤销。
#[tokio::test(start_paused = true)]
async fn a_revoked_session_ends_an_idle_stream_within_one_interval() {
    let verdict = Arc::new(AtomicU8::new(VALID));
    let ctx = signed_in(&store(&verdict));
    let mut guarded = GuardedStream::new(&ctx, futures_util::stream::pending::<u8>());
    let started = tokio::time::Instant::now();
    verdict.store(REVOKED, Ordering::SeqCst);
    assert_eq!(end(guarded.next().await), StreamEnd::Unauthorized);
    assert!(started.elapsed() <= REVALIDATE_INTERVAL);
    assert_eq!(
        StreamEnd::Unauthorized.error().code(),
        Some("authentication_expired")
    );
}

#[tokio::test(start_paused = true)]
async fn the_stream_survives_brief_store_outages_and_ends_after_the_grace_checks() {
    let verdict = Arc::new(AtomicU8::new(DOWN));
    let ctx = signed_in(&store(&verdict));
    let mut guarded = GuardedStream::new(&ctx, futures_util::stream::pending::<u8>());
    let started = tokio::time::Instant::now();
    assert_eq!(end(guarded.next().await), StreamEnd::Unavailable);
    let checks = started.elapsed().as_secs_f64() / REVALIDATE_INTERVAL.as_secs_f64();
    assert!(
        checks > f64::from(UNAVAILABLE_GRACE_CHECKS - 1),
        "ended after {checks} intervals"
    );
}
