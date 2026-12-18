# kxed-client-core

[Tauri](../tauri/README.md) 和 [WebView](../webview/README.md) 共享这套 Rust 客户端逻辑。接入时先确定哪个窗口能调用主应用，再处理登录和资源更新。

## 主窗口与远程身份

1. 用 `ClientOptions::new()` 设置主窗口。默认标签为 `main`，默认接纳的来源见 [BUNDLED_ORIGINS](src/host.rs)。`origin` 追加正式来源，`dev_origin` 只在打开调试断言的构建中生效。
2. 用应用标识创建 `Keychain::system`。macOS、iOS 和 Windows 使用系统存储。其他平台要先用 `credentials::register_platform_spi` 提供 `SecureCredentialSpi`，或直接传 `Keychain::with_spi`。安全存储不可用会返回 `503 authentication_unavailable`。
3. 配置远程路由时，先注册 `SnapshotPlugin`，用 `trust_guard` 声明本地允许的身份来源。`ClientHost::new` 检测到 `RpcRouter` 却找不到 `Session` 时会报错。`ClientOptions::login` 和 `logout` 指定由宿主处理的远端登录与退出函数名。
4. 每次调用从窗口读取 `Source { label, origin }`。`ClientHost::call` 校验来源、过程名和幂等键。需要确认令牌的调用使用 `call_confirmed`。窗口标签和来源都要匹配，不能直接相信页面传来的身份。

本机授权取最近一次远端确认的身份快照。`idle_timeout` 默认 30 分钟，远端身份本身的有效期也会限制访问。网络暂时不可达时保留快照，远端拒绝身份时清除。遇到 `401 authentication_expired` 先恢复联网复查身份。遇到 `authorization_guard_not_registered` 检查受信任的 guard。

## 流与窗口生命周期

宿主以窗口标签和 `call_id` 共同定位调用。订阅允许最多 256 帧未确认，消费端每处理 32 帧确认一次。多报确认数不会扩大窗口。默认等待额度超过 30 秒时关闭订阅。刷新和关窗调用 `cancel_webview`，取消单条调用用 `cancel`。重新进入页面时依据业务游标重新订阅。

## 安装和回滚资源

`OtaManager` 在两个资源槽之间切换，按 SHA-256 在 `assets-cas` 下复用文件。宿主需要提供下载器、内置资源和确认超时检查。服务端入口见 [Delivery](../../crates/plugins/docs/DELIVERY.md)。

| 时机 | 调用与结果 |
| --- | --- |
| 冷启动 | 先调用 `on_startup`。上次已切换却未确认的版本回退到健康槽或内置资源 |
| 检查更新 | `check_and_stage` 用 Ed25519 核验清单原文，再处理吊销、`min_runtime` 和包摘要。吊销表以 `SignedRevocations`（`revocations.json` 响应体原始字节加 `revocations.json.sig` 内容）传入，服务端返回 404 时传 `None`。签名不符、`app_id` 不是本应用、序号低于已记录值都会拒绝，且不改动已记录的序号。验签通过过一次之后再传 `None`，以 `RevocationListMissing` 拒绝 |
| 准备资源 | 全量包校验 ZIP 的 SHA-256。增量入口 `stage_incremental` 复用已缓存内容，调用方提供可信清单，吊销表传法同上。`RuntimeUpdateRequired` 表示先升级原生运行时 |
| 激活 | `activate_staged` 切换到待确认槽。若传了 `OriginCacheClearer`，清理范围限当前来源的 HTTP 缓存 |
| 确认或回退 | 新页面可以响应后调用 `notify_ready`。宿主定时调用 `check_confirm_timeout`，超过确认期限（默认 10 秒）会回退并记录失败的构建号和摘要 |

分包走 `install_pack_zip`、`resolve_pack_asset` 和 `unload_pack`。`install_pack_zip` 接收 `pack.json` 响应体原始字节、`pack.json.sig` 内容、整包 ZIP 和吊销表，验签后只从这份字节解析清单，再核对摘要、`minShellBuild` 和吊销。默认配额为 256 MiB。`gc_packs_to_quota` 优先移除长期未用且未固定的包。原生资源不得包含 `sw.js`。

## 隔离子应用

从已验证的分包清单创建 `PackAcl`，通过 `with_procedure_capability` 绑定过程与能力，再交给 `SubAppRouter::register_pack`。同步吊销表后，打开窗口前调用 `is_allowed_open`。子应用只使用独立通道。`payment.request` 与 `privacy.authorize` 还要求宿主实现 `HostConfirmation` 并放行。

在仓库根目录运行 `cargo test --locked --manifest-path clients/Cargo.toml -p kxed-client-core --test core_ota_subapp`。用例覆盖[切槽回滚、分包配额、子应用权限与凭据不可用](tests/core_ota_subapp.rs)。
