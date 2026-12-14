//! Tauri capability ACL 自检：主壳 RPC 仅授权给 `main_label` 的本地页面；子应用严禁访问宿主 `kxed_rpc`。

use tauri::ipc::Origin;
use tauri::{Context, Runtime};

/// 主壳 `build.rs` 里传给 `AppManifest::commands` 的核心 RPC 命令名。
pub const COMMANDS: [&str; 3] = ["kxed_rpc", "kxed_rpc_cancel", "kxed_rpc_ack"];

/// OTA 状态与健康确认命令。
pub const OTA_COMMANDS: [&str; 2] = ["kxed_ota_notify_ready", "kxed_ota_status"];

/// 子应用独立受限通道命令。
pub const SUBAPP_COMMANDS: [&str; 1] = ["kxed_sub_rpc"];

/// 只授权主窗口、不写 `remote.urls` 的 capability：sd loopback 页面与外部页面都调不到。
pub const CAPABILITY: &str = include_str!("../capabilities/kxed.json");

const PROBE: &str = "kxed-acl-probe";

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
            return Err(format!(
                "`{command}` is not granted to the `{main_label}` window; declare kxed_tauri::COMMANDS with AppManifest::commands in build.rs and add capabilities/kxed.json"
            ));
        }
        let open = authority
            .resolve_access(command, PROBE, PROBE, &Origin::Local)
            .is_some()
            || authority
                .resolve_access(command, main_label, main_label, &remote)
                .is_some();
        if open {
            return Err(format!(
                "`{command}` is granted beyond the `{main_label}` window or to remote pages; grant it to the main window only"
            ));
        }
    }
    Ok(())
}

/// 核对子应用窗口禁止持有宿主 `kxed_rpc` 权限，且 `kxed_sub_rpc` 不对远端公网开放。
pub fn check_subapp_acl<R: Runtime>(
    context: &mut Context<R>,
    subapp_label: &str,
) -> Result<(), String> {
    let authority = context.runtime_authority_mut();
    let remote = Origin::Remote {
        url: "https://evil.example.com/"
            .parse()
            .map_err(|error| format!("{error}"))?,
    };
    for command in COMMANDS {
        if authority
            .resolve_access(command, subapp_label, subapp_label, &Origin::Local)
            .is_some()
        {
            return Err(format!(
                "sub-app window `{subapp_label}` must not be granted host command `{command}`"
            ));
        }
    }
    for command in SUBAPP_COMMANDS {
        if authority
            .resolve_access(command, subapp_label, subapp_label, &remote)
            .is_some()
        {
            return Err(format!(
                "`{command}` must not be granted to remote origin on `{subapp_label}`"
            ));
        }
    }
    Ok(())
}
