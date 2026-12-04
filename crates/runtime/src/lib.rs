//! `kxed` 统一运行时能力包，按 Cargo feature 组合提供集群通信底座、类型化过程调用、后台任务与定时调度、事件总线、在线状态跟踪与有状态 Resident。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(feature = "resident", feature = "task"))]
mod capped_bytes;
#[cfg(any(feature = "fabric", feature = "presence", feature = "resident"))]
mod sync;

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
