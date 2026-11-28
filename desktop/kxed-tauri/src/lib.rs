//! kxed 的 Tauri 胶水：三个 IPC 命令、放置与转发、钥匙串里的 token、远程身份快照与嵌入的 kxed 进程。
//! webview 只调 `invoke("kxed_rpc")`，去向、token 与身份都在 Rust 侧，token 不经 IPC 返回给页面。

mod acl;
mod calls;
mod commands;
mod desktop;
mod embedded;
mod keychain;
mod login;
mod page;
mod process;
mod snapshot;
mod stream;

pub use acl::{check_acl, CAPABILITY, COMMANDS};
pub use calls::WINDOW;
pub use commands::{
    install, install_unchecked, kxed_rpc, kxed_rpc_ack, kxed_rpc_cancel, page_load,
};
pub use desktop::{Desktop, DesktopOptions, Source};
pub use embedded::{desktop_config, exit_requested, stable_port, start_embedded, Embedded};
pub use keychain::Keychain;
pub use page::{open_page, PageSessions, PAGE_COOKIE};
pub use process::{init_tracing, single_instance};
pub use snapshot::{Session, SnapshotPlugin, AUTHORIZATION_GUARD_NOT_REGISTERED};
pub use stream::{rejection, LAG_LIMIT};
