//! `kxed` 统一运行时能力包，按 Cargo feature 组合提供集群通信底座、类型化过程调用、后台任务与定时调度、事件总线、在线状态跟踪与有状态 Resident。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(feature = "procedure", feature = "task"))]
pub(crate) mod business_trace;

#[cfg(any(feature = "event", feature = "resident", feature = "task"))]
#[doc(hidden)]
pub mod capped_bytes;
#[cfg(any(feature = "fabric", feature = "presence", feature = "resident"))]
pub(crate) use kxed_core::sync;

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http_client;

#[cfg(feature = "redis-script")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis-script")))]
pub mod redis_script;

#[cfg(feature = "tls-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "tls-client")))]
pub mod tls_client;

#[cfg(feature = "cluster-transport")]
#[cfg_attr(docsrs, doc(cfg(feature = "cluster-transport")))]
pub mod cluster_transport;

#[cfg(feature = "fabric")]
#[cfg_attr(docsrs, doc(cfg(feature = "fabric")))]
pub mod fabric;

#[cfg(feature = "procedure")]
#[cfg_attr(docsrs, doc(cfg(feature = "procedure")))]
pub mod procedure;

#[cfg(feature = "task")]
#[cfg_attr(docsrs, doc(cfg(feature = "task")))]
pub mod task;

#[cfg(feature = "event")]
#[cfg_attr(docsrs, doc(cfg(feature = "event")))]
pub mod event;

#[cfg(feature = "presence")]
#[cfg_attr(docsrs, doc(cfg(feature = "presence")))]
pub mod presence;

#[cfg(feature = "resident")]
#[cfg_attr(docsrs, doc(cfg(feature = "resident")))]
pub mod resident;
