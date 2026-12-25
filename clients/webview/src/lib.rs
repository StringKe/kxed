//! `kxed-webview`（方案四）：自研跨平台 WebView 宿主运行时。
//! 桌面端基于 `wry + tao`（零 Tauri 上层框架），移动端导出 C-ABI / UniFFI 边界对接 iOS Swift 与 Android Kotlin 极薄原生壳。

pub mod capability;
#[cfg(desktop)]
pub mod desktop;
pub mod ffi;
pub mod ipc;
pub mod linux_probe;
pub mod protocol;
pub mod subapp;

pub use capability::{HostCapabilityProvider, HostCapabilityRegistry};
#[cfg(desktop)]
pub use desktop::{DesktopShell, DesktopShellConfig, MultiWebviewContainer};
pub use ffi::KxedMobileCore;
pub use ipc::{IpcDispatcher, IpcInbound, IpcOutbound, bridge_init_script};
pub use linux_probe::{LinuxRenderDecision, LinuxWebKitProbe};
pub use protocol::{WebviewOriginCacheClearer, serve_webview_request};
pub use subapp::{SubAppChildSpec, WebviewSubAppManager};
