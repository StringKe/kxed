#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod algo;
pub mod codec;
pub mod col;
#[cfg(feature = "crypto")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto")))]
pub mod crypto;
pub mod fs;
pub mod id;
pub mod money;
pub mod net;
pub mod redact;
pub mod retry;
pub mod text;
pub mod time;
pub mod url;
