# 通用交付与吊销控制面（`delivery`）

启用 `delivery` 并注册 `DeliveryPlugin`，用同一份发布记录提供应用更新清单、Tauri 更新信息、Sparkle 订阅源和按需分包。管理端通过 `DeliveryHandle` 写入发布记录，客户端通过[公开 HTTP 端点](#公开-http-端点默认前缀-_delivery)读取。

若应用还要托管 Native Shell 静态页面或渲染 TSX，可用 [`NshPlugin::with_shared_delivery()`](NSH.md#存储契约与可选默认实现) 共用存储、签名和吊销列表。

## 快速接入

`delivery` 需要当前源码。下例假设应用与 `kxed` 仓库在同一父目录，路径和本地补丁见[源码接入](../../../docs/how-to/UPGRADING.md#在独立项目试用当前源码)。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = ["delivery"] }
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

默认在内存中保存发布记录。导入 `AppCtxDelivery` 后，使用 `ctx.delivery()?` 获取句柄。只注册插件不会生成更新包。以下选项放在`config` 目录的 `delivery.toml`，构建器显式传入的值优先。

| 配置项 | 默认值 | 用途 |
| --- | --- | --- |
| `prefix` | `/_delivery` | 公开更新和吊销路由前缀，可用 `with_prefix` 指定 |
| `public_base_url` | 未设置 | Tauri 更新清单将相对资源地址解析为绝对地址时使用，要求 HTTP 或 HTTPS |
| `signing_key_base64` | 未设置 | Base64 编码的 32 字节 Ed25519 种子或 PKCS#8 DER 私钥。也可通过 `with_signing_key` 传入 |

签名密钥从部署环境加载。使用 `public_key_base64()` 获取对应公钥，供客户端核对。未配置签名密钥时，通用更新清单仍可生成，`latest.json.sig` 返回 404。发行前应分别验证清单、签名和资产摘要。

## 核心模型与能力

| 类型 | 用途 |
| --- | --- |
| `BundleFormat` | 区分 `WebBundle`（WebView 家族共享热更包）与 `NshPackage`（`.nshpkg`） |
| `BundleRelease` / `NewBundleRelease` | 热更新包元数据与发布入参（含 `build` 严格递增防回滚与 `min_runtime` 门控） |
| `RuntimeRelease` / `NewRuntimeRelease` | 原生底座整包发布，按开放平台目标键（`macos-aarch64`、`macos-x86_64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android` 等）登记归档、签名、商店链接与 zstd 差分补丁 |
| `PackRelease` / `NewPackRelease` | 通用按需大资源分包与子应用包（`packs/<pack-id>`），支持 `min_shell_build`、可选 `entry` 与 `permissions` ACL 白名单 |
| `RevocationList` | `sequence` 严格单调递增防重放的吊销列表，支持按包 SHA-256、分包标识及签名密钥 ID 吊销 |
| `DeliverySigningKey` | Ed25519 密钥对封装，结合 `verify_ed25519_signature` 与 `sha256_hex` 完成分离签名与摘要校验 |

## 发布、升级与回退

| 写入入口 | 发布前核对 | 发布后核对 |
| --- | --- | --- |
| `publish_bundle` | 应用、渠道、文件名合法，内容非空，`build` 高于同应用同渠道当前值 | 读取 `latest.json`，确认包摘要、大小和最低运行时要求 |
| `publish_runtime_release` | 先用 `upload_asset` 上传自托管文件，或提供外部下载地址。按目标列出归档、签名和补丁 | 核对目标平台键、下载地址和更新客户端需要的签名 |
| `publish_pack` | 同分包用递增构建号。核对最低底座构建号、入口相对路径和权限 | 取独立的分包清单及签名，核对资源摘要 |
| `publish_revocation_list` | 同一应用的 `sequence` 必须递增，保留仍有效的吊销项 | 用 `latest_revocation_list` 和客户端可见清单核对过滤结果 |

`build` 或吊销序号回退会返回 409。需要恢复旧内容时，以更高构建号和新资产文件名重新发布，避免复用已经长缓存的 URL。非法输入返回 400，缺少目标资源返回 404，存储或签名异常返回 500。参见[发布边界测试](../src/delivery/tests/edge_cases.rs)。

客户端界面文案也走分包发布，用 [`publish_messages`](I18N.md#发布客户端文案)，不要直接调用 `publish_pack`。

### 按比例提供更新

`DeliveryRollout::new(percentage, salt)` 将比例限制到 100 以内。应用用 `matches(subject)` 判断某台设备、用户或租户是否命中，或用 `select(subject, &candidate, &fallback)` 选取记录。保持主体和盐值不变，从 10% 放量到 30% 时原先命中的主体仍命中。

跨端实现可对照 [`rollout_bucket`](../src/delivery/rollout.rs)。对「盐值、冒号、主体」串联的字节计算 SHA-256，取前 8 字节按大端无符号整数对 100 取余。应用需要在选择版本的地方调用这一逻辑。内置公开清单按应用与渠道查询，不会从请求中自动推断灰度主体。

### 生成 Sparkle 订阅源

内置 `appcast-mac.xml` 由当前清单的 macOS 平台资源生成。默认识别 `macos-aarch64`、`darwin-aarch64`、`macos-x86_64`、`darwin-x86_64` 和 `macos-universal`。相同下载地址只生成一项。没有候选资源返回 404。

默认最低系统版本为 `13.0`。自定义输出时，将 `SparkleAppcastOptions` 传给 `build_sparkle_appcast_xml`，按需设置 `with_base_url`、`with_target_keys` 或 `with_minimum_system_version`。下载包的签名来自平台资源的 `signature` 字段，需在发布时提供。参见 [Sparkle 与分桶测试](../src/delivery/tests/sparkle.rs)。

## 存储契约与物理表

默认使用 `MemoryDeliveryStore`，重启后记录和文件消失。需要自行维护存储时实现 `DeliveryStore`，通过 `DeliveryPlugin::new().with_store(...)` 注入。

持久化时同时开启 `delivery-sql` 与[数据库驱动](SEAORM.md)，注册 `SeaOrmPlugin` 后让交付插件使用 `with_sql_store()`。`SqlDeliveryStore` 使用雪花主键。默认表为 `kxed_delivery_bundles`、`kxed_delivery_runtimes`、`kxed_delivery_packs`、`kxed_delivery_revocations` 和 `kxed_delivery_blobs`。

用 `DeliveryTables::with_prefix(...)` 统一调整表名前缀，或用 `DeliveryTables::nsh_compat()` 复用已有的 Native Shell 表。更换表名不会迁移原数据，切换前要核对现有发布和吊销记录。`RevocationList` 和 `NshRevocationList` 没有 `signature` 字段，吊销表的建表语句不再含 `signature` 列，已有数据库里残留的列会被忽略。

## 公开 HTTP 端点（默认前缀 `/_delivery`）

| GET 路径 | 返回内容与缓存策略 |
| --- | --- |
| `{prefix}/updates/{app_id}/{channel}/latest.json` | 合并底座发布、最新未吊销 OTA 包与活跃分包索引的更新清单（`no-cache` + `ETag`） |
| `{prefix}/updates/{app_id}/{channel}/latest.json.sig` | Base64 编码的 Ed25519 分离签名（`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/tauri.json` | Tauri Updater 兼容 JSON，含 RFC 3339 `pub_date` 与平台键，`no-cache` |
| `{prefix}/updates/{app_id}/{channel}/appcast-mac.xml` | [Sparkle 订阅源](#生成-sparkle-订阅源)，支持 `ETag` 和条件读取 |
| `{prefix}/updates/{app_id}/{channel}/notes.<locale>.md` | 指定语言的发行说明 Markdown（`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/assets/{file_name}` | 同源热更包、归档或差分补丁，附 `X-Content-SHA256`、`ETag` 与 `public, max-age=31536000, immutable` |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/pack.json` | 单个按需分包或子应用包清单（支持 `latest.json` 别名，含 `minShellBuild`、`entry`、`permissions`，`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/pack.json.sig` | 分包清单的 Ed25519 分离签名（支持 `latest.json.sig` 别名，`no-cache`） |
| `{prefix}/updates/{app_id}/{channel}/packs/{pack_id}/assets/{file_name}` | 分包资产下载，附 `X-Content-SHA256`、`ETag` 与不可变长缓存头 |
| `{prefix}/revocations/{app_id}/revocations.json` | 最新签名吊销清单（`no-cache` + `ETag`）；同目录 `revocations.json.sig` 提供分离签名 |

主清单 `latest.json` 的 `package` 带 `releaseKeyId`，值取自发布时的 `release_key_id`。客户端据此对照吊销表的 `revoked_keys`，判断签发密钥是否已被吊销。

## 客户端如何校验吊销表

`revocations.json.sig` 一律由服务端签名密钥对 `revocations.json` 实际返回的字节签名。未配置签名密钥时返回 404。客户端按下面的顺序处理。

1. 对响应体的原始字节验分离签名，不要先解析再重新序列化。签名不符时拒绝更新。
2. `app_id` 与本应用不符，或 `sequence` 低于已记录的序号，也拒绝更新，且不改动已记录的序号。
3. 验签通过过一次之后，吊销表再缺失（404）就拒绝更新，防止剥离吊销表让已吊销的包复活。服务端从未发布过吊销表时，客户端没有验过签，更新照常进行。

各端的实现见 [Native 核心](../../../clients/core/README.md)和 [Capacitor](../../../clients/capacitor/README.md#更新和子页面)。
