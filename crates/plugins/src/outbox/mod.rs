//! 统一 SQL Outbox + Relay 底座与出站 HTTP 投递器。
//!
//! 供 `notify`（`kxed_notify_outbox`）、`domain_events`（`kxed_domain_outbox`）、
//! `webhook`（`kxed_webhook_outbox`）与 `search::sync` 共同复用多副本原子租约、指数退避、停机还租、死信与统一出站 HTTP 投递逻辑。

mod backoff;
#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http;
mod lease;
mod policy;
mod relay;
#[cfg(any(
    feature = "outbox-sql",
    feature = "notify",
    feature = "domain-events-sql",
    feature = "webhook-sql",
    feature = "search"
))]
pub mod sql;

pub use backoff::BackoffSchedule;
pub use lease::LeaseOwner;
pub use policy::OutboxRelayPolicy;
pub use relay::{
    run_managed_relay_loop, run_relay_loop, surrender_with_deadline, ManagedRoundOutcome,
    StopBudget, StopGate,
};
