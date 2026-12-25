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

pub use acl::{CAPABILITY, COMMANDS, OTA_COMMANDS, SUBAPP_COMMANDS, check_acl, check_subapp_acl};
pub use commands::{
    install, install_unchecked, kxed_ota_notify_ready, kxed_ota_status, kxed_rpc, kxed_rpc_ack,
    kxed_rpc_cancel, kxed_sub_rpc, page_load,
};
#[cfg(desktop)]
pub use embedded::stable_port;
pub use embedded::{Embedded, desktop_config, exit_requested, start_embedded, start_in_process};
pub use kxed_client_core::{
    AUTHORIZATION_GUARD_NOT_REGISTERED, ClientHost as Desktop, ClientOptions as DesktopOptions,
    Keychain, LAG_LIMIT, PAGE_COOKIE, PageSessions, Session, SnapshotPlugin, Source, WINDOW,
    rejection,
};
pub use ota::{
    TauriOriginCacheClearer, consume_runtime_update_projection, register_kxed_app_protocol,
};
#[cfg(desktop)]
pub use page::open_page;
pub use process::init_tracing;
#[cfg(desktop)]
pub use process::single_instance;
#[cfg(desktop)]
pub use subapp::open_subapp_window;
pub use subapp::{SubAppLaunchSpec, TauriSubAppState};
