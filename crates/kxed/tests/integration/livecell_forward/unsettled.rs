//! owner 收下命令却不回执：写命令按结果未知回 409，只读 QUERY 保持可重试的 503。

#![cfg(feature = "livecell")]

use super::plugin;
use super::support::{
    config_with, event_body, get_metrics, metric_value, peer_fabric_with, peer_tag, post_message,
    start_app, wait_convergence,
};
use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, ReplyParts,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct SilentOwner {
    asks: AtomicUsize,
    queries: AtomicUsize,
}

impl MailboxHandler for SilentOwner {
    fn on_tell(&self, _env: Envelope) {}

    fn admit_parts(
        &self,
        _mode: InboundMode,
        _parts: &EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        self.asks.fetch_add(1, Ordering::SeqCst);
        let payload = String::from_utf8_lossy(parts.envelope().payload.as_ref());
        if payload.contains(r#""kind":"query""#) {
            self.queries.fetch_add(1, Ordering::SeqCst);
        }
        Box::pin(std::future::pending::<Result<ReplyParts, AskHandlerError>>())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unanswered_write_is_outcome_unknown_while_an_unanswered_query_stays_retryable() {
    let owner = Arc::new(SilentOwner::default());
    let peer = peer_fabric_with(0xBEEF + 20, owner.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
            ("livecell.forward.timeout", serde_json::json!("300ms")),
        ]),
        plugin(),
    )
    .await;
    wait_convergence(&peer, &running).await;
    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let unknown = loop {
        let response = post_message(running.http, &event_body(&foreign, "conn", "csrf", 3)).await;
        if response.status == 409 {
            break response;
        }
        assert_eq!(response.status, 503, "{}", response.body);
        assert!(
            tokio::time::Instant::now() < deadline,
            "event never reached the owner"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(owner.asks.load(Ordering::SeqCst) >= 1, "{}", unknown.body);
    assert!(
        !unknown.headers.contains("retry-after"),
        "{}",
        unknown.headers
    );

    // 负载下 placement 可能短暂 Unsettled，query 不出本机也回 503；ask 也可能晚于本端超时才到 owner。
    // 每次都必须是可重试的 503，直到 owner 见到一条 query，才证明转发出去的 query 同样可重试。
    let query_body =
        event_body(&foreign, "conn", "csrf", 3).replace(r#""kind":"event""#, r#""kind":"query""#);
    while owner.queries.load(Ordering::SeqCst) == 0 {
        let query = post_message(running.http, &query_body).await;
        assert_eq!(query.status, 503, "{}", query.body);
        assert!(
            query.headers.contains("retry-after: 1"),
            "{}",
            query.headers
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "query never reached the owner"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let metrics = get_metrics(running.http).await;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_forward_total{operation=\"message\",outcome=\"timeout\"}"
        ) >= Some(2)
    );
    running.shutdown().await.unwrap();
}
