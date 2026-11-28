//! Tauri 缺省把自定义命令开放给所有窗口，只有 `build.rs` 用 `AppManifest::commands` 声明后才进入 capability。
//! 应用照抄 `capabilities/kxed.json` 与 README 里的 `build.rs`；[`check_acl`] 在启动时确认只有主窗口能调用。

use tauri::ipc::Origin;
use tauri::{Context, Runtime};

/// `build.rs` 里传给 `AppManifest::commands` 的命令名。
pub const COMMANDS: [&str; 3] = ["kxed_rpc", "kxed_rpc_cancel", "kxed_rpc_ack"];

/// 只授权主窗口、不写 `remote.urls` 的 capability：sd loopback 页面与外部页面都调不到。
pub const CAPABILITY: &str = include_str!("../capabilities/kxed.json");

/// 不存在的窗口名：用来证明命令没有开放给任意窗口。
const PROBE: &str = "kxed-acl-probe";

/// 三个命令都必须对主窗口的本地页面放行，对其他窗口与远程页面拒绝；不满足时启动失败。
pub fn check_acl<R: Runtime>(context: &mut Context<R>, main_label: &str) -> Result<(), String> {
    let authority = context.runtime_authority_mut();
    let remote = Origin::Remote {
        url: "http://127.0.0.1/"
            .parse()
            .map_err(|error| format!("{error}"))?,
    };
    for command in COMMANDS {
        if authority
            .resolve_access(command, main_label, main_label, &Origin::Local)
            .is_none()
        {
            return Err(format!("`{command}` is not granted to the `{main_label}` window; declare kxed_tauri::COMMANDS with AppManifest::commands in build.rs and add capabilities/kxed.json"));
        }
        let open = authority
            .resolve_access(command, PROBE, PROBE, &Origin::Local)
            .is_some()
            || authority
                .resolve_access(command, main_label, main_label, &remote)
                .is_some();
        if open {
            return Err(format!("`{command}` is granted beyond the `{main_label}` window or to remote pages; grant it to the main window only"));
        }
    }
    Ok(())
}
