#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod algo;
pub mod codec;
pub mod col;
#[cfg(feature = "crypto")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto")))]
pub mod crypto;
#[cfg(feature = "draw")]
#[cfg_attr(docsrs, doc(cfg(feature = "draw")))]
pub mod draw;
#[cfg(unix)]
#[doc(hidden)]
pub mod freeze;
pub mod fs;
pub mod head;
pub mod id;
pub mod log_gate;
pub mod money;
pub mod net;
pub mod redact;
pub mod retry;
#[doc(hidden)]
pub mod sync;
pub mod text;
pub mod time;
pub mod url;
