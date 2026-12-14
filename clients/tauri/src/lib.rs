//! `kxed-tauri`：基于 `kxed-client-core` 的全平台 Tauri 宿主胶水。
//! 纯 RPC 直调 `procedure::Session::open`，解除对本地 127.0.0.1 loopback 的强依赖；`single_instance` 与 `open_page`（Livecell sd 按需 loopback）收拢在 `#[cfg(desktop)]`。

pub mod acl;
pub mod commands;
pub mod embedded;
pub mod ota;
#[cfg(desktop)]
pub mod page;
pub mod process;
pub mod subapp;

pub use acl::{check_acl, check_subapp_acl, CAPABILITY, COMMANDS, OTA_COMMANDS, SUBAPP_COMMANDS};
pub use commands::{
    install, install_unchecked, kxed_ota_notify_ready, kxed_ota_status, kxed_rpc, kxed_rpc_ack,
    kxed_rpc_cancel, kxed_sub_rpc, page_load,
};
#[cfg(desktop)]
pub use embedded::stable_port;
pub use embedded::{desktop_config, exit_requested, start_embedded, start_in_process, Embedded};
pub use kxed_client_core::{
    rejection, ClientHost as Desktop, ClientOptions as DesktopOptions, Keychain, PageSessions,
    Session, SnapshotPlugin, Source, AUTHORIZATION_GUARD_NOT_REGISTERED, LAG_LIMIT, PAGE_COOKIE,
    WINDOW,
};
pub use ota::{
    consume_runtime_update_projection, register_kxed_app_protocol, TauriOriginCacheClearer,
};
#[cfg(desktop)]
pub use page::open_page;
pub use process::init_tracing;
#[cfg(desktop)]
pub use process::single_instance;
#[cfg(desktop)]
pub use subapp::open_subapp_window;
pub use subapp::{SubAppLaunchSpec, TauriSubAppState};
