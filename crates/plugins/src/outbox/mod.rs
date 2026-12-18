//! 统一 SQL Outbox + Relay 底座与出站 HTTP 投递器，供 `notify`、`domain_events`、`webhook` 与 `search::sync` 复用。

mod backoff;
mod disposition;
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
#[cfg(any(feature = "domain-events", feature = "notify"))]
pub(crate) mod trace;
#[cfg(feature = "redis")]
mod wakeup;
mod worker;

pub use backoff::BackoffSchedule;
pub use disposition::{format_uncertain_reason, DeliveryDisposition};
pub use kxed_utils::retry::JitterMode;
pub use lease::LeaseOwner;
pub use policy::OutboxRelayPolicy;
pub use relay::{
    run_managed_relay_loop, run_relay_loop, surrender_with_deadline, ManagedRoundOutcome,
    StopBudget, StopGate,
};
#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub use wakeup::{RedisWakeupBus, RedisWakeupSubscriber};
pub use worker::{run_managed_worker_loop, ManagedWorkerConfig};
