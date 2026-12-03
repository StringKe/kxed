//! 轻量 PWA HTTP 辅助：`manifest.webmanifest`（[`WebManifest`]）与 Service Worker 脚本响应（[`service_worker_response`]）。

mod manifest;
mod service_worker;
#[cfg(test)]
mod tests;

pub use manifest::{ManifestIcon, WebManifest};
pub use service_worker::service_worker_response;
