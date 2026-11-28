#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod ctx;
mod error;
mod plugin;
mod service;

pub use ctx::AppCtxDeviceLease;
pub use error::DeviceLeaseError;
pub use plugin::{DeviceLeaseCapability, DeviceLeasePlugin};
pub use service::{DeviceLease, Lease};
