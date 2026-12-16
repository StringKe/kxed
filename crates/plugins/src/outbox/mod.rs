//! 统一 SQL Outbox + Relay 底座与出站 HTTP 投递器，供 `notify`、`domain_events`、`webhook` 与 `search::sync` 复用。

mod backoff;
#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http;
mod lease;
mod policy;
mod relay;
pub(crate) mod trace;
#[cfg(any(
    feature = "outbox-sql",
    feature = "notify",
    feature = "domain-events-sql",
    feature = "webhook-sql",
    feature = "search"
))]
pub mod sql;

pub use backoff::BackoffSchedule;
pub use kxed_utils::retry::JitterMode;
pub use lease::LeaseOwner;
pub use policy::OutboxRelayPolicy;
pub use relay::{
    run_managed_relay_loop, run_relay_loop, surrender_with_deadline, ManagedRoundOutcome,
    StopBudget, StopGate,
};
