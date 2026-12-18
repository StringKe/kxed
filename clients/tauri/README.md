# kxed-tauri

在 Tauri 应用里把页面调用交给 Rust 宿主。`Desktop` 和 `DesktopOptions` 是[客户端核心](../core/README.md)的 `ClientHost` 与 `ClientOptions`。主窗口用 IPC 调用过程，独立页面另选加载地址。

## 配置主窗口

1. 在宿主的 `build.rs` 中把 `kxed_tauri::COMMANDS` 交给 `AppManifest::commands`。按[权限示例](capabilities/kxed.json)只给主窗口本地页面授予调用、取消和确认权限。窗口名改动时同步修改权限、`main_label` 和 `install` 的参数。
2. 使用 `install(builder, &mut context, main_label)` 注册命令和窗口回调。若缺主窗口权限，或把主命令放给其他窗口、远程页面，自检会返回错误。
3. 在应用启动阶段传入 `App`、`AppHandle`、`Keychain` 和 `DesktopOptions`。选择下表中的启动方式。宿主会尝试恢复登录并启动周期复查。
4. 退出请求交给 `exit_requested`。刷新页面会取消该窗口的在途调用。关闭窗口还会撤销它的页面会话。

| 场景 | 入口与边界 |
| --- | --- |
| 主窗口只调用过程 | `start_in_process` 通过进程内会话调用。`Embedded::loopback_url()` 返回 `None`，不保存固定端口。嵌入应用启动时仍会传入 `127.0.0.1:0` |
| 桌面端需要本地 Livecell 页面 | `start_embedded` 复用数据目录中的 `kxed-port`。`open_page` 用独立存储打开页面，本地会话可通过仅 HTTP 可读的 Cookie 传入。macOS 的窗口级存储隔离要求 14 或更高版本 |
| 只使用远程页面 | `open_page` 优先使用远程专用路由的地址。没有远程地址和桌面回环地址时会报错 |

`single_instance`、`stable_port`、`open_page` 和 `open_subapp_window` 仅在桌面端提供。

## 区分更新与子应用权限

- 启用更新时另行配置 `OTA_COMMANDS`，注册 `register_kxed_app_protocol` 并管理 `Arc<OtaManager>`。用 `kxed_ota_status` 查 `enabled` 和 `pendingSlot`。没有管理器时，`kxed_ota_notify_ready` 也可返回成功，不能只据此判断已确认更新。
- 子应用使用 `SUBAPP_COMMANDS`、`TauriSubAppState` 和 `check_subapp_acl`。`subapp::prepare_subapp_launch` 生成入口、内容安全策略和注入脚本。`kxed_sub_rpc` 要求调用窗口标签为 `subapp-<app_id>`，不匹配时返回 `subapp_label_mismatch`。主窗口权限示例不包含这两组扩展命令。

从仓库根目录运行 `cargo test --locked --manifest-path clients/Cargo.toml -p kxed-tauri --test ipc`。参见[窗口与流控用例](tests/ipc/main.rs)和[进程内启动测试](tests/in_process.rs)。
