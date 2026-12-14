# 通用交付与吊销控制面（`delivery`）

启用 `delivery`，注册 `DeliveryPlugin`，为 Tauri、CapacitorJS、自研跨平台 WebView 与 Native Shell 提供统一的 OTA 热更新、原生底座发布、按需资源分包与防重放吊销控制面。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["delivery"] }
```

<!-- 不编译：此片段位于应用的异步入口，需在 kxed 应用中运行。 -->
```rust,ignore
use kxed::plugins::delivery::DeliveryPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().plugin(DeliveryPlugin::new()).run().await
}
```

## 核心模型与能力

| 类型 | 用途 |
| --- | --- |
| `BundleFormat` | 区分 `WebBundle`（WebView 家族共享热更包）与 `NshPackage`（`.nshpkg`） |
| `BundleRelease` / `NewBundleRelease` | 热更新包元数据与发布入参（含 `build` 严格递增防回滚与 `min_runtime` 门控） |
| `RuntimeRelease` / `NewRuntimeRelease` | 原生底座整包发布，按开放平台目标键（`macos-aarch64`、`macos-x86_64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android` 等）登记归档、签名、商店链接与 zstd 差分补丁 |
| `PackRelease` / `NewPackRelease` | 通用按需大资源分包与子应用包（`packs/<pack-id>`），支持 `min_shell_build`、可选 `entry` 与 `permissions` ACL 白名单 |
| `RevocationList` | `sequence` 严格单调递增防重放的吊销列表，支持按包 SHA-256、分包标识及签名密钥 ID 吊销 |
| `DeliverySigningKey` | Ed25519 密钥对封装，结合 `verify_ed25519_signature` 与 `sha256_hex` 完成分离签名与摘要校验 |

## 存储契约与物理表

默认使用内存存储 `MemoryDeliveryStore`（基于 `bytes::Bytes` 零拷贝与预计算 SHA-256）。自定义存储实现 `DeliveryStore`，通过 `DeliveryPlugin::new().with_store(...)` 注入。

需要持久化时，启用 `delivery-sql`，注册 `SeaOrmPlugin`，调用 `with_sql_store()`。`SqlDeliveryStore` 默认使用 `kxed_delivery_*` 5 张物理表（`kxed_delivery_bundles`、`kxed_delivery_runtimes`、`kxed_delivery_packs`、`kxed_delivery_revocations`、`kxed_delivery_blobs`）和雪花主键。可用 `DeliveryTables::with_prefix(...)` 派生前缀表名，或用 `DeliveryTables::nsh_compat()` 平滑复用既有 `kxed_nsh_*` 物理表。

## 公开 HTTP 端点（默认前缀 `/_delivery`）

| GET 路径 | 返回内容与缓存策略 |
| --- | --- |
| `{prefix}/updates/{app_id}/{channel}/latest.json` | 合并底座发布、最新未吊销 OTA 包与活跃分包索引的更新清单（`no-cache` + `ETag`） |
| `{prefix}/updates/{app_id}/{channel}/latest.json.sig` | Base64 编码的 Ed25519 分离签名（`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/tauri.json` | Tauri Updater 兼容 JSON 投影（含 RFC 3339 `pub_date` 与 `darwin-*` / `macos-*` 目标键，`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/notes.<locale>.md` | 指定语言的发行说明 Markdown（`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/assets/{file_name}` | 同源热更包、归档或差分补丁，附 `X-Content-SHA256`、`ETag` 与 `public, max-age=31536000, immutable` |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/pack.json` | 单个按需分包或子应用包清单（支持 `latest.json` 别名，含 `minShellBuild`、`entry`、`permissions`，`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/pack.json.sig` | 分包清单的 Ed25519 分离签名（支持 `latest.json.sig` 别名，`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/assets/{file_name}` | 分包资产下载，附 `X-Content-SHA256`、`ETag` 与不可变长缓存头 |
| `{prefix}/revocations/{app_id}/revocations.json` | 最新签名吊销清单（`no-cache` + `ETag`）；同目录 `revocations.json.sig` 提供分离签名 |
