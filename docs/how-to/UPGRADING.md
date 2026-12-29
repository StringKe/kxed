# 从 0.0.19-alpha 升级到当前源码

先在应用的 `Cargo.lock` 核对 `kxed` 的来源。`v0.0.19-alpha` 标签与当前工作区沿用同一个版本号，发布包里没有标签之后添加的接口。只维护发布版的项目请配套阅读[该标签的文档](https://github.com/StringKe/kxed/tree/v0.0.19-alpha/docs)。

## 在独立项目试用当前源码

假设应用和仓库是同级目录，仓库目录名为 `kxed`。在应用的 `Cargo.toml` 中使用本地依赖。下面以验证码为例，改用其他能力时替换 `features`。路径相对于写下这段配置的清单。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = ["auth-otp"] }
```

要与仓库测试使用同一套[本地补丁](../../third_party/README.md)，在应用工作区的根清单合并下面四项。应用自己的工作区不会自动继承依赖仓库的补丁。已有同名补丁时先核对来源和版本，避免误换整个依赖树。

```toml
[patch.crates-io]
sqlx-core = { path = "../kxed/third_party/sqlx-core" }
sqlx-sqlite = { path = "../kxed/third_party/sqlx-sqlite" }
object_store = { path = "../kxed/third_party/object_store" }
rquickjs-sys = { path = "../kxed/third_party/rquickjs-sys" }
```

在独立副本更新应用的锁文件并审阅差异，再运行以下命令。`manifest_path` 应指向本地检出的 `crates/kxed/Cargo.toml`，`source` 应为 `null`。若路径仍在注册表缓存中，检查应用里是否有另一个版本的 `kxed`。

```bash
cargo metadata --locked --format-version 1 |
  jq '.packages[] | select(.name == "kxed") | {version, source, manifest_path}'
cargo tree --locked -e features -i kxed
cargo check --locked
```

## 独立编译失败时先查什么

仓库同时编译多个包时，其他依赖可能已经打开了示例所需的特性。用上面的独立项目复现报错，先确认依赖来自当前源码，再按下表处理。

| 现象 | 处理 |
| --- | --- |
| 旧版本只开 `batch-ingest` 就找不到 `tokio::fs` | 旧版本要在应用中启用 `tokio/fs`。当前源码由[批量写入](../../crates/plugins/docs/BATCH-INGEST.md)插件启用该特性 |
| 主工作区能编译，`clients/` 报锁文件需要更新 | 客户端使用独立的清单和锁文件。按[客户端检查步骤](../../clients/README.md#核对两个工作区的锁文件)在副本中重新解析并比较，保留原锁以便回退 |

## 旧特性如何迁移

对照 [0.0.19-alpha 清单](https://github.com/StringKe/kxed/blob/v0.0.19-alpha/crates/kxed/Cargo.toml)与[当前主包清单](../../crates/kxed/Cargo.toml)，先在应用里搜索下表第一列的旧名字。替换依赖后核对导入路径、注册代码和配置。有些能力已默认提供，有些改由其他插件实现。

| 标签中的名字 | 当前入口 | 还要改什么 |
| --- | --- | --- |
| `authz` | `auth` | [AuthPlugin](../../crates/plugins/docs/AUTHZ.md) 同时接入身份和 Cedar 策略。重新验证允许、拒绝与行级筛选 |
| `otp` | `auth-otp` | 通过 `kxed::plugins::auth::otp` 接入[验证码](../../crates/plugins/docs/OTP.md)，多实例确认缓存共享 |
| `mesh-iam`、`mesh-iam-sql`、`mesh-iam-redis` | `auth-sync` 加选定的授权存储 | 按[授权同步](../../crates/plugins/docs/AUTH-SYNC.md)注册 Mesh 与 Auth，重建清单、角色模板和授权镜像。SQL 选对应的 `auth-*` 驱动，Redis 使用 `auth-redis` |
| `device`、`ip` | `client-meta-device`、`client-meta-ip` 或 `client-meta` | 统一注册 `ClientMetaPlugin`，分别准备[设备规则](../../crates/plugins/docs/DEVICE.md)和 [IP 数据库](../../crates/plugins/docs/IP.md) |
| `device-update` | `client-meta-device` 和 `client-meta-update` | 保留设备识别，按[设备手册](../../crates/plugins/docs/DEVICE.md)配置规则来源。设置更新地址时注册 `HttpClientPlugin` |
| `ip-update` | `client-meta-ip` 和 `client-meta-update` | 保留 IP 识别，按 [IP 手册](../../crates/plugins/docs/IP.md)配置地址库。设置更新地址时注册 `HttpClientPlugin` |
| `device-lease` | `session-lease` | 根据[设备租约](../../crates/plugins/docs/DEVICE-LEASE.md)检查缓存共享、持有者和接管条件 |
| `features` | `settings`，后台另选 `settings-fly` | 用[功能开关](../../crates/plugins/docs/FEATURES.md)声明作用域和默认值，验证普通用户与覆盖范围内用户分别得到什么值 |
| `search-clickhouse`、`search-lake` | `analytics-clickhouse`、`analytics-lake` | [聚合分析](../../crates/plugins/docs/ANALYTICS.md)与全文检索分别配置，检查报表实际使用的后端 |
| `draw` | `utils-draw` | 从 [`kxed::utils::draw`](../../crates/plugins/docs/DRAW.md) 调用，移除原插件接线 |
| `utils-id`、`utils-compression` | `kxed::id` 和 `kxed::utils::codec` 默认可用 | 移除旧特性声明。解压时按[工具包说明](../../crates/utils/README.md)指定输出大小上限。HTTP 响应压缩另选 `compression` |
| `utils-all` | 按需选择 `utils-crypto`、`utils-draw` 和默认模块 | 对照[工具包清单](../../crates/utils/Cargo.toml)逐项核对原来的调用 |
| `utils-algo-graph`、`utils-crypto-rsa`、`utils-crypto-pq` | 当前主包没有同名开关 | 先定位实际依赖的算法和类型，再决定应用侧替代实现。仅移除特性名无法迁移这些调用 |

旧版的 `device-update` 与 `ip-update` 会连带开启对应的识别功能。只选 `client-meta-update` 时无法导入 `kxed::plugins::client_meta::ClientMetaPlugin`。同时更新设备规则和 IP 库时，把 `client-meta` 和 `client-meta-update` 一起写入应用清单。注册 `ClientMetaPlugin` 与 `HttpClientPlugin` 后，分别验证规则加载和下载失败时旧数据是否仍可用。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = ["client-meta", "client-meta-update"] }
```

## 从 axum 迁移到 `kxed::http`

kxed 的 HTTP 层不再依赖 axum。`kxed::axum` 和 `kxed::tower_http` 已删除，没有兼容别名。工具链至少需要 Rust 1.101.0。先在应用里找出全部旧写法。

```bash
rg -n 'axum|tower_http|tower::' --glob '*.rs' --glob 'Cargo.toml'
```

应用从 `kxed::http` 导入。只依赖 `kxed-core` 的插件和库从 `kxed_core::http` 导入，并从 `Cargo.toml` 移除 `axum`。

### 替换导入路径

| 原写法 | 当前写法 |
| --- | --- |
| `kxed::axum::http::{HeaderMap, StatusCode, ..}`、`kxed::axum::body::{Body, Bytes, to_bytes}` | `kxed::http::{HeaderMap, StatusCode, Body, Bytes, to_bytes, ..}` |
| `kxed::axum::extract::{Path, Query, Form, Extension}`、`kxed::axum::Json` | `kxed::http::extract::{Path, Query, Form, Extension, Json}` |
| `kxed::axum::extract::State` | `kxed::http::State` |
| `kxed::axum::extract::Request` | `kxed::http::Request` |
| `kxed::axum::response::{IntoResponse, Response, Html, Redirect}` | `kxed::http::response::{IntoResponse, Response, Html, Redirect}` |
| `kxed::axum::response::sse::{Sse, Event, KeepAlive}` | `kxed::http::sse::{Sse, Event, KeepAlive}` |
| `kxed::axum::middleware::{from_fn, from_fn_with_state, Next}` | `kxed::http::middleware::{from_fn, from_fn_with_state, Next}` |
| `kxed::axum::extract::ws::{WebSocketUpgrade, Message}` | `kxed::http::ws::{WsUpgrade, WsMessage}` |
| `kxed::axum::extract::DefaultBodyLimit::max(n)` | `kxed::http::BodyLimit::layer(n)` |
| `kxed::axum::serve(listener, router)` | `kxed::http::serve(listener, router)` |

### 选择路由器

`kxed::http` 有两个路由器，`get`、`post` 等函数也各有一套，不能混用。

| 用途 | 路由器 | 方法函数 |
| --- | --- | --- |
| 在 `App::routes` 中注册应用路由 | `kxed::http::Router`，方法接收 `&mut self` | `kxed::http::get` 或 prelude 中的 `get` |
| 沿用 axum 的链式写法、`with_state`，或交给 `serve`、`HttpListenerService` | `kxed::http::CoreRouter`，即 `kxed_core::http::Router` | `kxed::http::router::get` 或 `kxed_core::http::get` |

现有的 axum 路由表改用 `CoreRouter` 改动最少。

<!-- 不编译：迁移片段，放进应用自己的工程里编译 -->
```rust,ignore
use kxed::http::router::get;
use kxed::http::{CoreRouter, State};

let routes = CoreRouter::new()
    .route("/version", get(|State(version): State<String>| async move { version }))
    .with_state("1.0".to_owned());
let app = kxed::App::new().http_router(routes);
```

### 改名的方法

| 原方法 | 当前方法 |
| --- | --- |
| `App::axum_router` | `App::http_router` |
| `Router::from_axum`、`into_axum`、`map_axum`、`merge_axum`、`nest_axum` | `Router::from_http`、`into_http`、`map_http`、`merge_http`、`nest_http` |
| `MethodRoute::from_axum`、`into_axum`、`map_axum` | `MethodRoute::from_core`、`into_core`、`map_core` |

接收或返回 `axum::Router` 的插件接口改用 `kxed_core::http::Router`，例如 `merge_main`、`http_fallback_route` 和 `PublicHttpGraphs::new`。`Session::inner` 返回 `tower_sessions_core::Session`。

### 改写中间件和测试

- `layer` 只接收实现 `kxed::http::middleware::Middleware` 的类型，不再接收 `tower::Layer`。简单逻辑用 `from_fn` 改写，其余实现 `Middleware::wrap`。
- 测试里的 `running.http().unwrap().oneshot(request).await.unwrap()` 改为 `running.http().unwrap().call_oneshot(request).await`，不再需要 `tower::ServiceExt`。

### 核对行为变化

- 路由合并冲突的报错前缀由 `conflicting axum router:` 改为 `conflicting http router:`。
- Procedure 路径参数解码后不是合法 UTF-8 时，仍返回 400，错误码由 `invalid_request_path` 改为 `invalid_path`。客户端按错误码分支时要一起改。
- WebSocket 握手不合法时返回 `invalid_websocket_upgrade`。缺少请求扩展时返回的错误码见[错误码参考](../reference/ERRORS.md)。
- 同时启用 `redis-tls` 和 `redis-tls-ring` 时使用 aws-lc-rs，此前使用 ring。

改完后运行 `cargo check --locked` 和应用自己的 HTTP 测试，再运行 `./app config check` 检查路由冲突。重点请求一遍自定义中间件、WebSocket、上传和 404 页面。

## 按业务检查新入口

新接入下列能力时，按需选择对应的特性。同一行列出的特性可按用途分别启用。存储、驱动和服务的要求见各项手册。

| 应用要做什么 | 当前特性 | 升级后先验证什么 |
| --- | --- | --- |
| 向第三方应用发放授权或支持通行密钥 | `auth-oauth-provider`、`auth-passkey` | [授权服务器](../../crates/plugins/docs/OAUTH-PROVIDER.md)校验回调地址和授权范围。[Passkey](../../crates/plugins/docs/AUTH.md)能完成登记与登录 |
| 运行聚合报表 | `analytics` | 核对[分析查询](../../crates/plugins/docs/ANALYTICS.md)的数据源和结果。外部后端的迁移见上表 |
| 记录领域事件并跨应用传递 | `domain-events`、`domain-events-sql`、`domain-events-mesh` | 按[领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)区分本地历史、SQL 持久化和远端接收，重放时检查去重 |
| 将业务写入与待投递记录一起提交 | `outbox`、`outbox-sql` | [Outbox](../../crates/plugins/docs/OUTBOX.md) 与业务写入使用同一事务，回滚后没有可投递记录 |
| 接收或发出第三方回调 | `webhook`、`webhook-http`、`webhook-sql` | 用[Webhook](../../crates/plugins/docs/WEBHOOK.md)分别验证拒绝错误签名、出站 HTTP 和投递恢复 |
| 生成 HTML 和首屏 | `view`、`web-ssr` | 核对[视图转义](../../crates/view/README.md)与 [Web SSR](../../crates/plugins/docs/WEB-SSR.md) 渲染失败后的页面响应 |
| 发布、撤销客户端资源 | `delivery`、`delivery-sql` | 依照[分发手册](../../crates/plugins/docs/DELIVERY.md)核对发布版本与撤销序号，实际确认由宿主完成 |
| 提供原生壳及首屏 | `nsh`、`nsh-sql`、`nsh-ssr` | 用 [Native Shell](../../crates/plugins/docs/NSH.md) 检查资源读取和首屏产物的版本是否一致 |
| 自动签发证书 | `tls-acme`、`tls-acme-route53` | 依照[TLS 配置](../reference/CONFIGURATION.md#tls-加密监听)核对域名、验证方式和续期 |
| 调试单次页面请求 | `debug-bar` | 按[调试条权限](../../crates/plugins/docs/DEBUG-BAR.md)核对查看者身份，换账号后不能读取其他用户的记录 |

## 前端包接口替换

下表列出 npm 包里已删除或改变语义的接口。先在前端工程搜索第一列的名字，再按第三列改写。行为细节见各包文档。

| 包和接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| `@kxed/game-pixi`：`texturePolicy`、`textureDestroyPolicy`、`StageTextureDestroyPolicy`、`destroy(boolean)` | 舞台销毁只销毁通过 `ownTexture()` 登记的纹理。销毁选项只剩 `removeView` 与 `preserveTextures` | 删除策略参数。原来靠 `'all'` 销毁的纹理逐个 `ownTexture()` 登记。登记会连纹理源一起销毁，从共享图集切的子帧要传 `{ keepSource: true }`，见[舞台销毁](../../clients/game/pixi/README.md#销毁时保留共享纹理) |
| `@kxed/game-pixi`：`restoreGsapTickerOnDestroy` | 默认 GSAP 驱动按舞台计数，最后一个舞台销毁时恢复全局 ticker | 删除该选项 |
| `@kxed/game-core`：`AudioBackendAdapter` | `setMasterGain` 与 `setTrackGain` 必选。`AudioPlayRequest.volume` 只含调用方音量 | 实现两个方法，在后端把主音量、静音、分轨增益与 `volume` 相乘，见[音频后端](../../clients/game/core/README.md#音频解锁和中断恢复) |
| `@kxed/game-core`：`createGameI18n` 的 `messages`、对象字典、`{score}` 占位符 | 文案改用 Fluent。`messages` 换成 `resources`，值是 FTL 文本。`loader` 返回 FTL 文本或 `?raw` 模块。需要另装 `@kxed/fluent` | 把字典改写成 `.ftl`：占位符写成 `{ $score }`，键名里的点换成 `-`，见[多语言文案](../../clients/game/core/README.md#多语言文案) |
| `@kxed/game-core`：`GameLocaleLoader`、`GameLocaleMessages`、`PreparedLocale` | 前两个类型已删除，第三个改名为 `PreparedGameLocale` | 用 `GameI18nOptions['loader']` 和 `GameI18nOptions['resources']` 取类型 |
| `@kxed/game-web`：`GameShell` 的 `kxed.shell.*` 键 | 改为 `kxed-shell-*`，驼峰名改成短横线，例如 `kxed-shell-rotate-to-portrait` | 按[外壳文案](../../clients/game/web/README.md#外壳和倒计时)改键名，没改的键会显示英文 |
| `@kxed/solid`：子应用宿主请求头 | 只把 `idempotency-key` 交给 `executeSubRpc` 和 `streamSubRpc` | 需要其他请求头（如用户确认凭据）时，由宿主在自己的 `executeSubRpc` 实现里加入，不能由子应用代填，见[嵌入子应用](../../clients/solid/README.md#嵌入子应用) |
| `rpc-ts`：`WsUnsequencedStreamPolicy.resubscribeDelayMs`、`WsSubscriptionStateEvent` | 重订间隔由 `WsOptions.reconnect` 设置。事件新增必填 `id` | 删除 `resubscribeDelayMs`，改在 `wsTransport` 传 `reconnect`。自己构造事件的测试代码补上 `id`，见[订阅重连](../../crates/plugins/docs/RPC-TS.md#websocket-订阅超时与重连) |
| `rpc-ts`：`ssrTransport` | `consumeOnce` 默认为 `true` | 需要同一份脱水数据多次命中时显式传 `consumeOnce: false` |
| `@kxed/capacitor`：`UpdaterRemoteFetcher` | `fetchLatestJson` 返回 `Uint8Array`。`fetchAssetManifest` 换成 `fetchBundle`。`fetchRevocations` 返回 `{ bytes, signature } \| null`。`UpdaterEngineOptions.unpackBundle` 必填，`AssetManifest` 类型已删除 | 按[更新流程](../../clients/capacitor/README.md#更新和子页面)的方法表改写 `remote`，并实现 `unpackBundle`。服务端须发布 `revocations.json.sig` |
| `@kxed/capacitor`：`OtaUpdaterStateMachine` | `appId` 必填。别的应用的吊销表以 `revocation_app_mismatch` 拒绝。`DeliveryPlatformAsset` 和 `DeliveryPatchAsset` 的 `sizeBytes` 改名为 `size_bytes` | 构造时传入 `appId`，把自己读取这两个类型的 `sizeBytes` 改成 `size_bytes` |
| 原生端 `installPack`（Android、iOS、Capacitor） | 只接收 `packId`。原生端自己下载 `pack.json`，验签、查吊销后按签名里的 `url`、`size` 和 `sha256` 下载整包 | 调用处只传 `packId`，不再传清单、地址或摘要 |
| Rust `clients/core`：`install_pack_zip`、`check_and_stage`、`stage_incremental`、`apply_revocations` | `install_pack_zip` 接收 `pack.json` 原始字节和签名。其余三个接收 `Option<SignedRevocations>`，`apply_revocations` 返回 `AppliedRevocations`。`PackManifest` 按 camelCase 序列化，新增 `release_key_id` | 把响应体原始字节和 `.sig` 内容交给核心，服务端 404 时传 `None`，见 [Native 核心](../../clients/core/README.md) |
| 旧的 `ota-state.json` 与吊销序号 | Rust 状态文件里已安装分包的清单从 snake_case 变成 camelCase，旧文件解析失败，不做兼容。三端旧状态里未经验签的吊销序号被忽略 | 删除状态文件后重新安装分包。首次验签通过后重新记录吊销序号 |
| `kxed-plugins`：`RevocationList`、`NshRevocationList` | 删除 `signature` 字段，SQL 建表不再含 `signature` 列，已有数据库里的残留列被忽略。`revocations.json.sig` 由服务端签名密钥对响应体签名，未配置密钥时返回 404 | 删除对该字段的读写，客户端按[吊销表校验步骤](../../crates/plugins/docs/DELIVERY.md#客户端如何校验吊销表)验签 |
| `kxed-livecell`：`MountedPage` | 新增公开字段 `viewer_scope` | 手写结构体字面量的代码补上该字段 |
| 原生 `<select multiple>`（没有 `data-livecell-value`） | 提交全部选中值的数组，没有选中时是空数组。以前只提交第一个选中值的字符串 | 手写原生多选框并按单个字符串接收的页面，把接收类型改成数组，例如 `Vec<String>` |
| `@kxed/capacitor`：`RevocationList` | 字段改为服务端的 snake_case，新增按 `revoked_packs` 吊销 | 自己构造或读取吊销表的代码改用 `revoked_keys`、`revoked_packages`、`revoked_packs` |

## Fly 自定义页面迁移（从 `PageSchema` 到 `PageContract`）

原半成品 `PageSchema` 以及 `Panel::page_schema` / `Cluster::page_schema` 已移除，统一由 [`PageContract`](../../crates/livecell/docs/FLY.md#自定义页面)、`PageGrid` 与 `Panel::fly_page` / `Cluster::fly_page` 接管，同时补齐实时鉴权、403/503 错误页、`PageActions` 页头与 390px 窄屏单列降级。

1. 新建页面结构体并实现 `PageContract`：`route()` 返回原路径段（如 `"workbench"`），`localized_label` 返回导航与页头标题，在 `mount` 加载所需指标或表格数据。
2. 将原 `PageSchema::make(..)` 中的 `.stat(..)`、`.span(..)`、`.chart(..)`、`.table(..)` 块原样迁入 `render` 中的 `body.grid(PageGrid::new()...)`；若页面同时包含维度切换、配置表单或附属表，直接在同一 `PageBody` 中组合 `PageTabs`、`FlyForm`、`FlyTable` 与 `PageContract::actions()`。
3. 将注册调用由 `Panel::page_schema(path, label, ..)` 或 `Cluster::page_schema(..)` 改为 `Panel::fly_page(factory)`（需覆写路由时用 `Panel::fly_page_at(path, factory)`）或 `Cluster::fly_page(factory)`。
4. 在应用里验证：有权限时导航与页面正常打开、窄屏下多列栅格自动折为单列，无权限时隐藏导航且直访返回 403。

## 弹窗字段开始按记录校验

`Record` 动作的弹窗里，`visible`、`required_if` 或选项读 `ctx.record()` 的字段，此前提交时读不到记录，值被丢弃，校验被跳过，页面仍提示成功。现在提交时读同一条记录，升级后要核对三件事：

- 以前能提交的空值或错误格式会被拦下，并在弹窗里显示错误。
- `run_action` 或 procedure 会收到这些字段的值。为绕开丢值写的兜底可以删掉。
- 页面停留期间记录在服务端已不可用时，提交返回无权限，刷新后重试。

在应用里搜索弹窗 schema 中的 `ctx.record()`，对每个动作各提交一次空值和一次正确值，再回查数据是否写入。

## RichText 字段迁移（从文档 JSON 到 HTML）

`RichText` 的取值是 [HTML 字符串](../../crates/livecell/docs/SDUI-FIELDS.md#富文本正文)，编辑器是 Jodit。框架不读文档 JSON。`0.0.19-alpha` 及更早的标签存的就是 HTML，数据不用转换，从第 3 步开始；跟随主干用过文档 JSON 的应用从第 1 步开始。

1. 用升级前的版本把存量 JSON 转成 HTML：调用旧的 `RichTextDoc::to_html(image_url, target_url)`。
   - `image_url` 返回 `/kxed-media/<token>`，再把结果里的 `/kxed-media/` 替换成 `media:`。旧接口会丢掉不是 http 或站内路径的图片地址，所以不能直接返回 `media:`。
   - `target_url` 返回占位地址 `https://link-target.invalid/<id>`，再把结果里的 `href="https://link-target.invalid/` 替换成 `data-link-target="`，字段用 `link_target_attribute` 改过属性名时换成那个名字。返回 `None` 时链接只剩文字，目标标识会丢失。
   - 旧版把颜色、背景色、字号、行距与对齐输出成 `data-kxed-text-color`、`data-kxed-text-background`、`data-kxed-text-size`、`data-kxed-line-height` 与 `data-kxed-text-align`，表格包在 `data-kxed-table` 里。新版不带这些样式。要保留版式，从升级前版本的 `crates/livecell/assets/richtext-body.css` 取出这些属性与 `table`、`th`、`td` 的规则，以及让空段落和连续空格可见的 `:empty::before` 与 `white-space` 规则，放进自己的 `content_css`。选择器去掉 `.kxed-rich-text-body` 前缀，`--kxed-rich-text-size-small`、`-large`、`-huge` 换成 `0.85em`、`1.25em`、`1.5em`。
2. 把列改成文本列，实体里的类型改成 `String`，空文档写空串。读表单数据时按字符串取值。
3. 改写编译不过的调用：`RichText::value` 传字符串，`RichTextTool::Heading` 换成 `Heading2` 或 `Heading3`。删除 `RichTextTool::DEFAULT`、`link_protocols`、`image_verify_token`、`image_unverified_tokens`、`RichTextDoc`、`RichTextRules` 与 `Dehydrate.sanitize_html` 的引用。`0.0.19-alpha` 的 `link_label`、`unlink_label`、`url_label` 与 `url_placeholder` 也已删除：链接面板是 Jodit 原生界面，文案随界面语言。
4. 展示处用 `TextEntry::rich_text(content_css, image_url)`。自己输出正文时，先把 `media:<token>` 换成真实地址。
5. 正文可能来自不可信的人时，在保存或展示前自己处理。框架不过滤 `RichText` 的内容。
6. 在应用里验证：打开已有记录，不改内容直接保存，数据库里的正文不变；再插入一张图片保存，详情页能显示。

## Livecell / SDUI / Fly 统一组合与契约升级

本轮移除旧双轨与位置专属接口，将动作、插槽、字段联动与页面组合收口为统一声明。先在应用里搜索下表第一列的旧名字并按第三列替换。

| 已删除或变更的接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| `OperationAction::resource_action(&self)` | 已删除（此前会丢弃授权与执行回调） | 改用 `op.into_action()` 或 `ResourceAction::from(op)`，无损保留全部回调 |
| `OperationAction::authorize`（在页面与直接调用间上下文不同） | 渲染期目标可见性走 `authorize_target(&OperationTargetCtx)`；提交期 `authorize` 统一接收已校验表单数据 | 按钮是否显示改写到 `authorize_target`，依赖表单字段的业务鉴权留在 `authorize` |
| `ResourceContract::actions() -> Vec<ResourceAction>` | 改为实例方法 `fn actions(&self) -> Vec<ResourceAction>`，可直接捕获 service/db | 给签名补上 `&self`，业务动作迁入 `OperationAction` 消除 `actions`/`authorize_action`/`run_action` 三处拆分 |
| `hint_action`、`Field::after_label_component`、`Section::heading_suffix` | 已删除；字段 8 个插槽与 `Section`/`CollapsePanel`/`Drawer`/`Modal`/`Table` 统一收 `IntoSchemaSlot`（文本自动 HTML 转义，组件与 `Action` 原位保留在 `RenderCtx`） | 直接把文本、组件、动作或元组传入 `after_label` / `after_content` / `Section::header_actions` / `Section::footer`；原始 HTML 显式传 `PreEscaped` 或 `SchemaSlot::raw_html` |
| `Section::body_visible_when`（此前仅视觉隐藏） | 容器 `visible_when` 与 `body_visible_when` 统一向子字段传播条件：隐藏即不校验不提交，除非子字段显式 `.saved(true)` | 纯视觉折叠改用 `Section::collapsible()` / `collapsed()`；整组停用不再需要给每个子字段重复写 `visible_when` |
| `ResourceContract::{create_form, edit_form, validator, create_validator, edit_validator, dehydrator, create_dehydrator, edit_dehydrator}` | 已删除，统一为 `FormScope { Create, Edit, InlineEdit, Import }` + `form_for(&self, scope)` / `validator_for(&self, scope)` / `dehydrator_for(&self, scope)` | 按 `scope` 覆写 `form_for`（或继续用静态 `form()`）；自定义校验/脱水只覆写 `validator_for` / `dehydrator_for`，新建、编辑、行内编辑与导入一致生效 |
| `FormChangeHandler`、`ResourceContract::form_change()` | 已删除 | 改在字段旁写 `.depends_on([...])`、`.after_state_updated(...)`、`.after_state_updated_async(...)` 与 `Select::remote_options(...)` / `options_async_with(...)`；Repeater 同行用 `get_sibling` / `set_sibling_if_empty`，无关选择字段自动保留浏览器本地处理 |
| `ResourceContract::render_hook` 与 `ListPage`/`ViewPage`/`CreatePage`/`EditPage::page(ResourcePage)` | 已删除 | 改用 `ResourceContract::{list_slots, view_slots, create_slots, edit_slots}` 或页面 `.slots(PageSlots::new()...)` 逐块替换 `header`/`actions`/`summary`/`content`/`sidebar`/`footer`；自定义页用 `PageWorkbench` + `RefreshPlan` 托管刷新 |
| 详情页手工维护 `detail_fields()` / `record_value()` 仅为了补展示字段 | `default_record_value` 自动收集 `detail()` 中的条目与 `Entry::needs_fields` / `Schema::needs_fields` / `SchemaComponent::projected_fields()` | 常规详情直接写 `detail()` 即可保留真实 `0`/`false`/`""`；仅极端动态分支或脱敏场景保留 `detail_fields()` / `record_value()` |

## 框架一致性与行为语义变更

下表列出框架级正确性与一致性治理中影响调用方的接口或默认语义变化。

| 模块与接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| 表前缀与 `AppStorageDefaults`（`Cache`/`Notify`/`Settings`/`Rollups`/`DomainEvents`） | 统一复用 `AppStorageDefaults` 与 `prefixed_table_name`（自动补 `_`、拒绝空串）；`SettingsPlugin::with_table_prefix` / `with_audit_table_prefix` 改为返回 `Self` 延迟校验 | 新应用只需在全局设 `AppStorageDefaults`；已有裸拼接物理表（如 `owncache_entries`）用 `with_tables` 显式映射原表名，切勿静默改表名 |
| `IdentityPlugin::default()` | 跟随配置 `identity.backend` 解析后端，并与 `database.auto_migrate` 保持一致；与 `with_memory()` / `with_sql()` 冲突时报错 | 删除为绕过旧默认行为写的重复切换代码；确认 `identity.backend` 与实际部署一致 |
| `NotifyStoreBackend::insert_notification_batches` | 删除非原子默认逐条循环，未实现原子批量的自定义存储写前拒绝 | 自定义后端实现原子批量接口，或调用方改用显式非原子入口 `NotifyMany::send_individually()` |
| `DomainEvents` 普通 `subscribe` | 默认 `SubscriptionMode::EveryEvent` 逐条投递，不再按 `entity_key` 水位丢弃重试事件 | 需要按实体只保留最新状态的订阅显式改为 `.latest_per_entity()` 或 `subscribe_versioned*` |
| `StateMachine` / `DomainEvents` / `Search` 事务写入 | 事务写入绑定已选 SQL 存储与表前缀，对非 SQL 句柄传入 SQL 事务写前返回 `Unsupported` | 确保使用事务的句柄已配置为 SQL 后端 |
| `kxed-spreadsheet` 异步导入 | 严格按 `AsyncImportRequest.mode` 执行提交与回滚，忽略冲突的 `ImportOptions.mode` | 在 `AsyncImportRequest` 上声明唯一提交模式 |
| `Delivery` 资产上传与发布 | 存储层原子拒绝同名不同内容覆盖，返回 `DeliveryError::AssetConflict`（HTTP 409） | 每次发布不同内容使用独立文件名或内容寻址路径 |
| `Resident` 回包解码失败 | 处理器已执行后的出站解码失败报 `ResidentCallError::ReplyUndeliverable`（`may_have_executed() == true`） | 调用方按 `may_have_executed()` 判断是否可安全自动重试 |
| `TaskSpec` 唯一键与互斥策略 | 统一由任务声明的提交策略作用于直接、批量、`.then`/`.catch` 与定时触发；内存模式注册前拒绝声明互斥或唯一键的定时计划 | 核对后继与定时任务上的 `UNIQUE`/`EXCLUSIVE_POLICY` 声明，内存模式移除冲突声明或改用持久存储 |
| `kxed_core::handler::CallFailure` 与 `kxed_utils::time::floor_bucket_secs` | `CallFailure` 新增 `error_code(&self) -> &str` 保留动态业务错误码；`floor_bucket_secs` 拒绝非整秒 `Duration` 返回 `None` | 按业务码匹配/上报改用 `error_code()`；亚秒分桶改用 `floor_bucket_ms` / `floor_bucket_nanos` |
| `@kxed/solid` SSR 脱水、`WebSsr` 清单与 `InspectPlugin` | Solid 脱水仅保留单一作用域键；`WebSsr` 与 Vite 插件共用 `server/build-id` 入口清单；仅启用 `InspectPlugin` 默认不再向 HTML 注入 DebugBar | 重建前端产物以写入 `server/build-id` 入口；需要页面调试条时显式启用 `DebugBarPlugin` |
| 生产 `all` 拓扑声明与注入内存存储守卫 | 生产环境（`KXED_ENV=production` / `prod`）以 `server.role = "all"` 且无 Fabric 组网运行时，不再静默回退 `server.multi_process = false`；显式注入的内存或本机目录后端同样参与 `ProcessTopology` 本地数据面检查 | 单实例生产 `all` 显式写入 `server.multi_process = false`（多实例写 `true`）；多进程部署下注入的后端切换为共享实现或写入 `fabric.allow_process_local` |
| `Collapse` 默认行为与外观 | 缺省同一时刻只展开一个面板，缺省外观是没有外框的 `Surface::Plain`，`accordion()` 已删除，新增 `Surface::Separated` | 删除 `.accordion()`；要同时展开多个写 `.multiple()`；要保留原来的外框写 `.surface(Surface::Auto)`；对 `Surface` 穷尽匹配处补 `Separated`；按类名写的样式与脚本把箭头改为 `.kxed-collapse-chevron`，删掉针对单开修饰类的选择器 |

## 组件缺省值与尺寸档变更

`kxed-livecell` 的一批组件改了缺省值、尺寸档和状态外观。先在应用里搜索下表第一列的组件、接口和类名，再按第三列改。改完重做按旧外观写的截图和浏览器用例。

| 组件与接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| `PinInput` | 缺省接受字母与数字，服务端不再拒绝字母 | 纯数字验证码写 `.numeric()` |
| `TextInput::password()`、`SecretInput` | 缺省带显示密码键；显示键不进 Tab 序 | 不要显示键时写 `.revealable_if(false)` |
| `TagsInput` | 缺省按 Enter 成标签，`split_keys` 在此基础上追加；没有草稿时 Enter 照常提交表单 | 删掉重复声明的 `Enter` |
| `Autocomplete` | 聚焦即展开，`min_chars` 缺省 0、`limit` 缺省不限，没有匹配时收起浮层 | 要旧行为写 `.min_chars(1)`、`.limit(10)`；要无匹配提示写 `.empty_message(...)`，覆盖过 `sdui-autocomplete-empty` 的翻译删掉该键 |
| `TreeSelect` | 缺省画连接线 | 不要连接线写 `.with_lines_if(false)` |
| `Indicator` | 取值 0 缺省显示；缺省主色、无描边 | 删掉 `.with_zero()`，要隐藏 0 写 `.without_zero()` |
| `Spin` | 缺省只向读屏播报文案 | 删掉 `.silent()`，要可见说明写 `.tip(...)` |
| `Skeleton` | 缺省带呼吸动画 | 删掉 `.active()`，不要动画写 `.without_animation()` |
| `Alert` | 缺省不画图标 | 删掉 `.without_icon()`，要图标写 `.icon(...)` |
| 通知 | 缺省停留 4 秒，指针停在任意一条上时全部暂停，焦点只暂停所在的那一条，离开后重新计时 | 需要更久时显式设置停留时长 |
| `ActionBar`、`List` 批量操作条 | 缺省固定在视口底部浮动 | 要内联在数据区上方时，`ActionBar` 写 `.position(ActionBarPosition::Top)`，`List` 写 `.action_bar_position(ActionBarPosition::Top)` |
| 批量操作条的结构 | 「清除选择」文字按钮改为行尾关闭键，外壳由 `role="toolbar"` 改为 `role="group"`，动作前加竖分隔线 | 按文字点清除的用例改按可访问名称「清除选择」点关闭键，按 `role="toolbar"` 查找的改查 `.kxed-action-bar` |
| 批量操作条的动作默认值 | 从 filled 36px 改为 `Default` compact-sm（26px），只有图标的为 lg ActionIcon；`PositionDefault::ACTION_BAR` 不再等于 `PAGE_HEADER` | 保持原外观时动作写 `.variant(Variant::Filled)` 与 `.size(Size::Sm)` |
| `ActionBar` 的 `sticky()` | 已删除 | 删掉调用，默认就是底部浮动 |
| `ActionBarPosition` | 新增 `BottomStart`、`BottomEnd` | 穷尽匹配它的代码补两个分支 |
| `Affix` | 缺省 `AffixPosition::FixedEnd(0)` | 要吸顶写 `.position(AffixPosition::StickyTop(0))` |
| `Anchor` | 缺省变体 `AnchorVariant::Filled` | 要侧边指示线写 `.variant(AnchorVariant::Line)` |
| `DatePicker` | 选完日期自动关闭浮层；`DateTimePicker` 不关 | 要保持打开写 `.close_on_date_selection_if(false)` |
| `Select`、`Cascader`、`TreeSelect` 等下拉 | 选中项不再铺浅主色底、不加粗，单选在行尾画勾；键盘当前项主色实心 | 依赖选中底色区分选项的样式与截图基线要更新 |
| `CardSection` | 缺省不带内边距，`inherit_padding()` 只补左右内边距 | 需要内边距处显式声明；样式里的 `kxed-card-section-inset` 改为 `kxed-card-section-padded` |
| `RingProgress` | 环心缺省留空 | 要显示合计百分比时传 `.center(...)` |
| `SemiCircleProgress` | 缺省线宽 6 | 要旧线宽写 `.thickness(8)` |
| 日期与时间字段 | 输入框没有日历或时钟图标；时间面板没有列头和确认按钮，点面板外或按 Esc 关闭 | 删掉依赖 `kxed-date-input-section`、`kxed-time-col-head`、`kxed-time-footer`、`kxed-time-done` 的样式与用例步骤 |
| `Tabs` | 没有滑动指示条 | 删掉针对 `.kxed-tab-ink` 的样式 |
| 过渡与 token | `kxed-motion-zoom-*`、`kxed-motion-slide-*` 与标题收紧字距的 token 已删除；`Tooltip` 延时改读 `--kxed-delay-tooltip-open`、`--kxed-delay-tooltip-close` | 过渡 class 改为 `kxed-motion-pop-*`；靠覆盖 `--kxed-delay-hover-*` 调 `Tooltip` 的主题改覆盖新名字 |

尺寸档按下表改写。「保持原大小」一列写的是最接近原几何的档位。

| 组件 | 原来（缺省档与各档） | 现在 | 保持原大小 |
| --- | --- | --- | --- |
| `Badge` | 缺省 sm；高 18/22/26/26/26px | 缺省 md；高 16/18/20/26/32px | 原 xs 写 `Sm`；原 sm 或不写的写 `Md`；原 md、lg、xl 写 `Lg` |
| `Tag` | 缺省 sm；高 18/22/26/26/26px | 缺省 sm；高 18/22/25/28/32px | xs、sm 不变（xs 字号变为 10px）；原 md、lg、xl 写 `Md` |
| `TagsInput`、`Cascader`、`TreeSelect` 的已选项 | 随字段档位 18/22/26/26/26px | 随字段档位 18/22/25/28/32px | 已选项没有单独档位 |
| `Chip`、`ChipGroup` | 缺省 sm；高 30/36/42/50/60px | 缺省 sm；高 23/28/32/36/40px | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `Slider` | 缺省 sm；拇指 16/20/24/30/36px，字段标题随档位 | 缺省 md；拇指 8/12/16/20/24px，字段标题不随档位 | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `ColorPicker` | 浮层各档 248px 宽 | 缺省 sm，取色区宽 180/200/240/280/320px | 写 `Md` |
| 日期与时间面板 | 缺省 sm；日格 lg 50px、xl 60px；时间单元高 30px | 缺省 sm；日格 lg 48px、xl 54px；时间单元高随档 24/28/32/36/40px | 档名不用改 |
| `Pagination` | 缺省 sm（36px）；30/36/42/42/42px | 缺省 md（32px）；22/26/32/38/44px | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `Avatar` | 缺省 sm（38px）；26/38/56/56/56px | 缺省 md（38px）；16/26/38/56/84px | 原 xs 写 `Sm`，原 sm 写 `Md` 或不写，原 md、lg、xl 写 `Lg` |
| `Card` | 缺省 sm；内边距 12/16/24/24/24px | 缺省 md；内边距 10/12/16/20/32px | 原 xs 写 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Lg` |
| `Progress`（线型） | 缺省 sm；轨道 4/8/12/12/12px | 缺省 md；轨道 3/5/8/12/16px | 原 xs 写 `Sm` 或 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Lg` |
| `Progress`（环形）、`RingProgress` | 缺省 120px；80/120/160/160/160px | 缺省 md（120px）；80/100/120/140/160px | 原 xs 写 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Xl` |
| `Spin` | 缺省 sm；22/36/44/44/44px | 缺省 md；18/22/36/44/58px | 原 xs 写 `Sm`，原 sm 写 `Md` 或不写，原 md、lg、xl 写 `Lg` |
| `LoadingOverlay` | 加载圈 44px | 加载圈 36px | 没有尺寸参数 |
| `Timeline` | 缺省 sm；字号 14px、条目间距 24px | 缺省 sm；字号 16px、条目间距 32px | 原字号没有对应档 |
| `Wizard` | 缺省 sm；序号圈 24/32/40/40/40px | 缺省 md；序号圈 34/36/42/48/52px | 原 xs 写 `Xs`，原 sm 写 `Xs` 或 `Sm`，原 md、lg、xl 写 `Md` |
| `FlowSteps` | 序号圈 32px | 序号圈 42px | 没有尺寸参数 |

## 内置样式进入层叠层

`kxed-livecell` 的内置样式和功能开关页的样式现在写在 `@layer foundation, components, patterns, shell` 四层里。页面外观不变，变的是应用样式与内置样式谁优先。

- **普通声明**：应用自己的样式不进层，总是优先于内置样式，不再看选择器权重和加载先后。原来靠加长选择器或靠后加载压过内置样式的写法照样有效，不用改。
- **`!important`**：优先级反过来，内置样式里带 `!important` 的声明压过应用里带 `!important` 的声明。

按下表自查应用样式：

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `a {}`、`button {}`、`input {}`、`h1 {}`、`* {}` 这类宽选择器 | 原来输给内置类，现在会改到后台里的按钮、链接和输入框 | 给选择器加上应用自己的类，限定在自己的内容里 |
| 用 `kxed-` 类名写的规则，权重不够而一直没有生效 | 现在会生效，悬停、焦点、禁用时的内置外观也可能被它盖住 | 删掉不需要的规则；只想改静态外观时，状态选择器也要一起写 |
| 用 `!important` 改下面几处的同名属性 | 应用的声明不再生效 | 去掉 `!important` 也压不过，改用应用自己的类或组件参数 |
| `__frontend/` 外部前端页经 `__theme.css` 引用主题 | 页面自己的样式总是优先，包括对 `--kxed-*` 变量和 `.kxed-color-*` 的改写 | 检查页面里写在 `:root` 上的同名变量，不想覆盖就删掉 |
| `livecell.assets.local_dir` 里放了旧版内置样式文件 | 旧文件不进层，会压过其余全部内置样式 | 从新版重新复制再改，保留首行的层顺序声明和 `@layer` 外壳 |
| 应用样式自己写了 `@layer` | 应用的层如果先于内置样式声明，会输给内置样式 | 去掉 `@layer` |

内置样式里带 `!important` 的只有这些：

- 查询筛选区 `.kxed-query-filter` 在宽屏的 `display`，以及 `.kxed-bar-filter-*` 按宽窄屏切换的 `display`。
- 带 `hidden` 属性的元素和空的全局搜索面板的 `display`，见[hidden 属性、书写方向与控件位移](#hidden-属性书写方向与控件位移)。
- 详情的行内条目 `.kxed-infolist-entry-inline` 的 `align-items` 与 `column-gap`。
- 窄屏堆叠表格 `[data-stack="narrow"]` 的 `min-width`，其单元格的 `width`、`min-width`、`text-align` 和多选格的 `inset-inline`。
- 空表格链接 `.kxed-table-empty-link` 的 `transform`，以及它所在固定列单元格的 `inset`。
- 切换配色的瞬间，整页元素的 `transition`（`:root[data-kxed-theme-switching]`）。

`[x-cloak]` 与富文本编辑器的覆盖规则不在层里，它们的 `!important` 仍按选择器权重和先后比较。

## 内置样式文件与旧类的变更

页面外观不变。只有按文件名引用或覆盖内置样式的应用，以及自己写了下面这些旧类名的应用需要改。先在应用里搜索：

```bash
rg -n 'fly-polish|fly-enhancements|uploads\.css|layouts\.css'
rg -n 'kxed-density-compact|kxed-topbar-clock|kxed-table-cell-(numeric|money|time)|kxed-expired|data-kxed-surface-force|kxed-scroll-shadow'
```

**文件名。** `fly-polish.css`、`fly-enhancements.css`、`uploads.css` 不再存在，新增 `input.css`、`tag.css`、`button-variants.css`。

| 应用里的写法 | 处理 |
| --- | --- |
| `livecell.assets.local_dir` 里有这三个文件的覆盖文件 | 删除它们，按下表把改动搬到新的归属文件 |
| `livecell.assets.local_dir` 里有其他内置样式的覆盖文件 | 规则换了文件，旧副本会缺规则或重复。从新版重新复制再改 |
| 自己拼页面，按文件名逐个引用 `assets/` 里的样式 | 去掉这三个文件名。引用 `livecell.css` 的补 `input.css`；引用 `components.css` 的补 `tag.css` 与 `layouts.css`；引用 `color.css` 并用到按钮的补 `button-variants.css`；引用 `collections.css` 并用到 Builder 的补 `collection.css`；引用 `livecell.css` 并用到选择面板或过期提示的补 `collections.css` 与 `notification.css`；引用 `motion.css` 并依赖顶端进度条的补 `route-skeleton.css`；引用 `pickers.css` 的补 `input.css`；引用 `choice.css` 的补 `components.css`；引用 `display.css` 并用到 `Spoiler` 的补 `spoiler.css`；引用 `pickers.css` 并用到 `Cascader` 的补 `cascader.css`；用到 `Transfer` 的把 `pickers.css` 换成 `transfer.css`，页面上另有其他选择器时两份都要 |
| `__frontend/` 外部前端页经 `__theme.css` 使用 `.kxed-button-*` 变体或 `.kxed-link` 的颜色 | `__theme.css` 只剩变量与 `.kxed-color-*`，按钮与链接的颜色要自己写 |

| 原文件里的内容 | 新的归属文件 |
| --- | --- |
| 嵌套卡片的边框与底色 | `surface.css` |
| 表格标签栏、金额与数字单元格 | `tables.css` |
| 金额输入框，选择器触发框与选择面板里原生下拉的外框 | `input.css` |
| 开关两侧文案与图标的排布 | `components.css` |
| `.kxed-link` 的颜色 | `buttons.css` |
| 过期提示的外框与按钮行 | `notification.css` |
| 点遮罩被拦下时的抖动 | 弹窗在 `actions.css`，抽屉在 `drawer.css` |
| `data-kxed-copy` 的复制反馈 | `slots.css` |
| 后台的侧栏、顶栏与页面标题 | `panel-navigation.css`、`panel.css`、`admin.css` |
| 后台的仪表盘卡片 | `widget.css` |
| 上传失败说明 | `fileupload.css` |
| 折叠正文 `Spoiler` | `spoiler.css` |
| 级联选择的分列、箭头与勾选框 | `cascader.css` |
| 穿梭框 `Transfer` | `transfer.css` |

`layouts.css` 改为每页都加载，应用不用再自己登记它。

**旧类。** 下面这些没有任何内置组件输出，已从样式里删除。应用自己写了这些名字的，样式不再生效，需要时在应用样式里自己定义。

| 名字 | 替代 |
| --- | --- |
| `.kxed-density-compact` | 表格用 `TableDensity`，控件用 `Size` |
| `.kxed-table-cell-numeric`、`.kxed-table-cell-money`、`.kxed-table-cell-time` | 使用 `Table` 的列组件 |
| `data-kxed-surface-force="card"` | 使用 `Surface` 参数 |
| `.kxed-topbar-clock`、`.kxed-topbar-clock-tz` | 无 |
| `.kxed-expired`、`.kxed-expired-panel` | 过期提示使用 `.kxed-expired-banner` |
| 关键帧 `kxed-scroll-shadow-start`、`kxed-scroll-shadow-end` | 无 |

## 组件变量改由外层赋值

一批组件变量现在可以写在外层容器上，对里面全部同类组件生效，名单见[用变量调整组件](../../crates/livecell/docs/SDUI.md#用变量调整组件)。组件自己不再声明它们，默认值写在读取处。没有写过这些变量的应用外观不变。先在应用样式里搜索：

```bash
rg -n -e '--kxed-(button-height|surface-pad|card-pad|collapse-pad-x|collapse-column-gap|widgets-track|notification-(accent|fg)|offline-notice-block-size)'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| 在 `.kxed-button`、`.kxed-section`、`.kxed-card` 等组件元素上赋值 | 对该元素照常生效，并继承给里面的同类组件 | 不想影响内层时，在内层设回 `initial` |
| 在外层容器上赋值 | 以前不起作用，现在会生效 | 删掉不需要的赋值 |
| 用 `var(--kxed-button-height)` 读取 | 取不到值 | 改成 `var(--kxed-button-height, var(--kxed-button-tier-height))` |
| 用 `var()` 读取名单里的其他变量 | 取不到值 | 补上名单里的默认值；`Card` 当前生效的内边距读 `--kxed-card-inset` |
| `--kxed-offline-notice-block-size` | 已删除 | 断线条的高度改用 `--kxed-alert-block-size` |
| 同一个元素手写了 `kxed-link` 与 `kxed-button` | 文字色由链接色变成按钮的颜色 | 去掉其中一个类 |

后台外壳与表格的变量另查一遍：

```bash
rg -n -e '--kxed-(sidebar-width|sidebar-collapsed|panel-gap|head-row-1-height)' -e '--kxed-(muted|text)\s*:'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `--kxed-sidebar-width`、`--kxed-sidebar-collapsed` 写在 `:root`、`.kxed-fly` 或 `PanelTheme::token` 里 | 以前不起作用，现在会改变侧栏宽度 | 不需要就删掉 |
| 用 `var(--kxed-sidebar-width)`、`var(--kxed-sidebar-collapsed)` 读取 | 取不到值 | 改成 `var(--kxed-sidebar-width, 16rem)`、`var(--kxed-sidebar-collapsed, 4rem)`。需要主列起始位置的读 `--kxed-panel-main-start` |
| `--kxed-panel-gap` 写在外层容器或 `:root` 上 | 以前不起作用，现在会改变内容区的内边距与块间距，手机宽度也用这个值 | 不需要就删掉 |
| 用 `var(--kxed-panel-gap)` 读取 | 取不到值 | 改成 `var(--kxed-panel-gap, var(--kxed-panel-gap-size))` |
| 只在侧栏或顶栏内部改 `--kxed-muted`、`--kxed-text` 等颜色 | 导航图标与租户切换器不再跟着变 | 改写 `--kxed-nav-icon-color`、`--kxed-nav-icon-hover`、`--kxed-nav-icon-active`、`--kxed-tenant-trigger-bd`、`--kxed-tenant-trigger-bg` |
| 某个区块单独写 `color-scheme` 做深色或浅色 | 区块里的 `--kxed-text`、`--kxed-border` 沿用整页的配色 | 在同一个区块上重新声明这两个变量 |

## 栅格按容器宽度分列

`body` 现在是名为 `kxed` 的尺寸容器。栅格、列表网格、详情、时间线、向导与穿梭框按所在容器的宽度换列：页面里看 `body`，抽屉与弹窗里看正文区。先在应用样式里搜索 `body` 规则和对这些列的覆盖：

```bash
rg -n -e '^\s*(html,\s*)?body\b' -e 'split\.css' -e 'kxed-query-filter' -e 'kxed-infolist'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `body { overflow-x: hidden }` 或其他 `overflow` | `body` 自己变成滚动容器，页面里吸顶的表头和侧栏失效 | 改写到 `:root` |
| 只给 `body` 设背景，并去掉了 `:root` 的背景 | 短页面下方露出底色 | 背景改写到 `:root` |
| 改过 `:root` 的字号 | 换列的位置随之变化，断点的 `rem` 按 `:root` 的字号换算 | 按新的位置检查一遍 |
| 按文件名引用 `split.css` | 文件不存在 | 去掉它。用到 `infolist.css`、`list.css`、`descriptions.css`、`timeline.css`、`wizard.css`、`transfer.css` 的页面同时引用 `layout.css`。使用默认样式清单的页面不用改 |
| 横排详情依赖 7.5rem 的标签列或各列等宽 | 标签列由同列最长的标签决定，上限 12rem，各列宽度不同 | 用 `label_width` 写固定的标签宽度 |
| 给查询筛选的字段写过 `grid-column` | 每列现在有标签与控件两条轨道 | 跨度乘 2 |
| 覆盖查询筛选字段区的 `grid-template-columns` 来改列数 | 会打乱标签与控件的对齐 | 给 `.kxed-query-filter` 赋 `--kxed-query-cols` |

有常驻滚动条的系统上，断点比原来晚约 15px 触发，因为容器宽度不含滚动条。

## 字段错误态与原生控件颜色

`kxed-field-invalid` 类不再输出。字段外壳的直接子元素里有一条没有 `hidden` 的 `.kxed-error` 时，控件显示为出错。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式里的 `.kxed-field-invalid` | 换成 `.kxed-field:has(> .kxed-error:not([hidden]))` |
| 自己写的控件要跟着变红 | 直接读字段外壳给出的变量，写法见下 |
| 测试断言这个类 | 改成断言错误行没有 `hidden` |
| 脚本判断字段有没有出错 | 查控件的 `aria-invalid` |

```css
.my-control {
  border-color: var(--kxed-field-border, var(--kxed-control-border));
  color: var(--kxed-field-text, inherit);
}

.my-control:focus {
  border-color: var(--kxed-field-ring, var(--kxed-ring));
}
```

可读的变量是 `--kxed-field-border`、`--kxed-field-ring`、`--kxed-field-text`、`--kxed-field-placeholder`、`--kxed-field-icon`，字段没有出错时取回退值。

`input` 与 `progress` 带 `accent-color: var(--kxed-primary)`，取所在容器的主色，没有 kxed 类名的勾选框、单选框、滑块与进度条因此从浏览器默认色变成主色。要保留默认色，给控件自己写 `accent-color: auto`，写在容器上不生效。

## 弹窗打开时锁定背景

弹窗、带遮罩的抽屉、筛选弹窗与抽屉、窄屏侧栏打开时，背景不能聚焦、不能点击、不能滚动。

```bash
rg -n 'data-kxed-scroll-lock|alertdialog|kxed-modal|kxed-drawer'
```

| 应用里的写法 | 处理 |
| --- | --- |
| 样式或脚本读 `:root[data-kxed-scroll-lock]` | 属性已删除。改成判断弹窗上的 `data-kxed-open`，或读根元素的 `overflow` |
| 自己拼 `.kxed-modal` 或 `.kxed-drawer` 结构 | 在根上加 `x-bind:data-kxed-open="open"`，抽屉写 `kxedOpen()`，否则打开时不锁背景滚动 |
| 自己写的浮层只有 `aria-modal="true"`，靠它在打开时挡住全局搜索的 Ctrl+K 与 ⌘K | 改用内置弹窗组件或原生 `<dialog>`，只写这个属性不再生效 |
| 测试用 `#lc-livecell-leave [role="alertdialog"]` 找离开确认框 | 改成 `#lc-livecell-leave[role="alertdialog"]`，它现在是原生 `<dialog>` |
| 测试在弹窗打开时点击背景里的元素 | 先关掉弹窗。背景带 `inert`，点击不会命中 |

## Rating、CodeEditor 与吸顶表头的结构

三个组件的 HTML 结构或滚动位置变了，只用内置外观的应用不用改。

| 组件 | 现在的结构 | 处理 |
| --- | --- | --- |
| `Rating` | 清除键在最前，分值从低到高 | 样式或脚本依赖倒序的，例如用 `:checked ~ .kxed-rating-star` 点亮，改用 `.kxed-rating-input:checked + .kxed-rating-star, .kxed-rating-star:has(~ .kxed-rating-input:checked)` |
| `CodeEditor` 的滚动与高度 | 都在外壳 `.kxed-code-editor-wrap` 上 | 读写 textarea 的 `scrollTop`，或给 textarea 写高度的脚本与样式改到外壳 |
| `CodeEditor::rows()` | 输出为外壳的 `--kxed-editor-rows`，textarea 不再带 `rows` | 手写同样结构的页面在外壳写 `style="--kxed-editor-rows:12"`，并去掉 `x-on:scroll="follow()"` |
| `max_height` 表格的表头 | 吸顶写在 `.kxed-table-head` 上，`--kxed-head-row-1-height` 已删除 | 改表头格 `top` 或 `z-index` 的样式改写到 `.kxed-table-head` |

## 本地显隐条件的取值规则

`visible_when`、`hidden_when` 与 `body_visible_when` 在浏览器里的判断现在和服务端用同一套规则。条件以 JSON 写在元素的 `data-kxed-when` 上，由 `x-show="$when"` 求值。写法不用改，下面这些取值的显隐会变：

| 条件 | 取值 | 服务端原来 | 浏览器原来 | 现在两侧 |
| --- | --- | --- | --- | --- |
| `checked()`、`eq(true)` | `"TRUE"`、`" yes "` 这类大小写或首尾空白不同的真值 | 成立 | 不成立 | 成立，`eq(false)` 相反 |
| `eq(false)` | `null` | 成立 | 不成立 | 成立 |
| `checked()`、`eq(true)` | 数组，如 `[1]` | 不成立 | 成立 | 不成立，`eq(false)` 相反 |
| `gt`、`ge`、`lt`、`le` | 数组，如 `[200]` | 不成立 | 可能成立 | 不成立 |
| 数值比较、`checked()` | `"0x10"`、`"0b1"`、`"Infinity"` | 不成立 | 可能成立 | 不成立 |
| `eq("a, b")` | `["a", "b"]` | 成立 | 不成立 | 成立。`eq("a,b")` 不成立 |
| `eq(1)` | JSON 数字 `1.0` | 不成立 | 成立 | 成立 |
| `eq(1)`、`eq(100)` | `"1.0"`、`" 1 "`、`"01"`；`"1e2"` | 不成立 | 不成立 | 成立 |
| `filled()` | `[""]`、`[null]` | 成立 | 不成立 | 成立 |
| `filled()` | `{}` | 不成立 | 成立 | 不成立 |
| `filled()` | 只有 U+0085 的字符串 | 不成立 | 成立 | 不成立 |
| `filled()` | 只有 U+FEFF 的字符串 | 成立 | 不成立 | 成立 |
| `eq('{"a":1}')` | 对象 `{"a": 1}` | 成立 | 不成立 | 成立 |

期望值写成数字的两行会同时改变服务端的校验与提交面，`ne` 与 `is_in` 也一样。其余各行只改变浏览器里的显隐。

| 现在的写法 | 要做的事 |
| --- | --- |
| `Condition::field("n").eq(1)`、`ne(1)`、`is_in([1, 2])`，并要区分 `1` 与 `1.0` | 期望值写成字符串，字符串只比文本。字段的值也要用字符串存：JSON 数字 `1.0` 到浏览器里就是 `1`，与服务端的文本不同。超过 2 的 53 次方的编号同样用字符串存 |
| 多选字段用 `eq("a,b")` 判断 | 改成 `eq("a, b")` |
| 数组字段用 `checked()` 或 `gt(..)` 判断有没有选中项 | 改成 `filled()` |
| 测试断言渲染出来的 `$get(..)` 表达式 | 改成断言 `data-kxed-when` 与 `x-show="$when"` |

`Rule::required_if_equals` 仍按文本比较，`1.0` 不等于 `1`。它与 `eq(1)` 配合使用时，把期望值写成字符串。

## 浮层与通知进入浏览器顶层

下拉、菜单、日期面板、气泡、问号说明与通知显示期间带 `popover="manual"`，由浏览器放在页面最上面的一层，收起后移除这个属性。它们不再被祖先的 `overflow` 或 `transform` 裁切。后打开的在上面，新到的通知排到最上。

```bash
rg -n -e '--kxed-z-(dropdown|tooltip|notification)' -e 'popover' -e 'kxed-(menu|overlay|tooltip)-panel'
```

| 应用里的写法 | 处理 |
| --- | --- |
| 用很大的 `z-index` 盖住浮层或通知 | 不再有效。要盖住浮层的元素改用 `popover` 或 `<dialog>` |
| 用 `--kxed-z-dropdown`、`--kxed-z-tooltip`、`--kxed-z-notification` 调整浮层与通知的叠放 | 不再有效，删掉 |
| 直接套用 `kxed-menu-panel`、`kxed-overlay-panel`、`kxed-tooltip-panel` 等类名，自己控制开合 | 面板自己写 `z-index`，或加 `popover` 属性 |
| 给内置浮层的面板写 `popover` 属性 | 去掉，运行时会改写它 |
| 应用自己的 `[popover]` 元素依赖浏览器默认的居中、边框与内边距 | 内置样式清掉了这些默认外观，要在应用样式里写上 |
| 不加载 `livecell.css`，或 `livecell.assets.local_dir` 里有它的覆盖文件 | 从新版重新复制，缺了 `:where([popover])` 那段时浮层会带浏览器默认的边框与内边距 |

会话过期提示与断线条不在顶层，和打开着的浮层重叠时被浮层盖住。「离开前确认」对话框打开期间，通知显示在它上面但不能点击。

## hidden 属性、书写方向与控件位移

带 `hidden` 属性的元素一律不显示，应用样式里的 `display` 压不过它，写 `!important` 也不行。要控制显隐就增删 `hidden` 属性。`hidden="until-found"` 不受影响。

从右到左的镜像读变量 `--kxed-dir`：从左到右是 `1`，从右到左是 `-1`，取自最近一层带 `dir="ltr"` 或 `dir="rtl"` 的元素。应用样式也可以用它，例如 `translate: calc(8px * var(--kxed-dir))`。

| 应用里的写法 | 处理 |
| --- | --- |
| 只用 CSS `direction` 或 `dir="auto"` 改方向 | 补上明确的 `dir="rtl"` 或 `dir="ltr"`，否则抽屉、开关、通知与滚动箭头不镜像 |
| `livecell.assets.local_dir` 里有 `tokens.css` 的覆盖文件 | 从新版重新复制。缺少 `--kxed-dir` 时开关、滑块与抽屉的位置会错 |
| 用 `transform` 覆盖勾选框、单选框、开关、滑块拇指、行内开关或窄屏侧栏 | 改写 `translate`、`rotate`、`scale`。继续写 `transform` 会和内置的位移叠加 |
| 读取 `--kxed-menu-line-box` 或 `--kxed-slider-direction` | 两个变量已删除。菜单项的内边距按自身行高计算，改 `line-height` 即可 |
| 元素有 `transition`，高度在固定值与 `auto` 之间切换 | 支持 `interpolate-size` 的浏览器现在会播放高度过渡。不需要时给该元素写 `interpolate-size: numeric-only` |

勾选框与单选框的标记是 `::before`，开关与行内开关的圆点是 `::after`，滑块拇指是 `.kxed-slider-thumb`，窄屏侧栏是 `.kxed-panel-sidebar`。

## 固定内联样式改成类

应用启动页、多选分组、半圆进度条、详情的行内条目、批量操作条的外层、即时筛选的外层与金额文本不再输出固定的 `style`，外观写在样式文件里，应用样式可以直接覆盖。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式或测试按 `style="..."` 的文本匹配这些元素 | 改成按类名匹配，如 `kxed-checkbox-group-header`、`kxed-infolist-entry-inline`、`kxed-money-value`、`kxed-fly-launcher-card` |
| 自己拼启动页文档，只登记 `ADMIN_STYLE` | 同时登记 `kxed_livecell::fly::APP_LAUNCHER_STYLE` |
| 传入不含 `Layout` 核心样式的 `head` | 启动页与导入导出页的 `<body>` 不再内联 `margin:0`，需要时自己写 |
| 按资源地址引用 `timezone-cookie.js` | 文件名不变，所在目录由 `fly/` 改为 `assets/` |

## 默认配色与首屏主题脚本

用 `Layout::theme` 传入的 `PanelTheme::default_mode` 对没有选过配色的用户一直有效，页面加载后不再变回跟随系统。用户选过以后以用户的选择为准，选「跟随系统」也算选过。只写在 `Panel::theme` 上的 `default_mode` 不会输出到页面，要同时传给 `Layout`。

首屏脚本 `theme.js` 在跟随系统时把 `<html>` 的 `data-kxed-theme` 写成 `system`，不再写算好的 `light` 或 `dark`。登录页和结果页打开期间，系统切换深浅色，页面会跟着变。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式只写了 `[data-kxed-theme="dark"]` | 系统深色下的登录页和结果页不再命中。优先改用 `light-dark()`，必须写选择器时照下面补上 `system` |
| 脚本读取 `data-kxed-theme` 判断深浅 | 值为 `system` 时用 `matchMedia('(prefers-color-scheme: dark)')` 判断 |
| 给 `<html>` 加 `dark` 类，让图表与热力图显示为深色 | 改写 `data-kxed-theme="dark"`，图表不再看这个类 |
| 自己拼 HTML，输出 `Layout::theme_script()` 或 `Layout::head_tags()` 的脚本标签 | 原样输出整个标签，不要只取 `src`。默认配色写在标签的 `data-kxed-default-theme` 属性上 |
| `livecell.assets.local_dir` 里放了 `theme.js` 的覆盖文件 | 从新版重新复制，旧副本不认默认配色 |

```css
:root[data-kxed-theme="dark"] .logo {
  filter: invert(1);
}

@media (prefers-color-scheme: dark) {
  :root[data-kxed-theme="system"] .logo {
    filter: invert(1);
  }
}
```

## 组件交互与页面脚本配套

下面这些交互由浏览器组件的方法完成，页面和脚本要配套：

- 下拉、自动完成、级联、树选择、日期时间与颜色选择、表格筛选下拉的开合，表单的保存前确认框。
- 页签、可关闭的 `Alert`、可折叠的条目与分节、`Collapse`、密码显示键、勾选列表搜索、`Spoiler` 与配色切换。
- 全局搜索框的展开、收起与快捷键，菜单的子菜单悬停，侧栏收起键的名称，Markdown 工具栏。
- `visible_when` 等条件的显隐。

发版时已经打开的页面仍用旧脚本。局部更新换进新的控件后，点击它们没有反应；已经在页面上的元素停在更新前的显隐状态，可能和服务端相反。控制台会报错，刷新页面后恢复。

直接使用这些组件、没有面板外壳的页面会多加载 `kxed-sdui-components.js`。它首次下载失败时，页签、折叠分节与折叠面板里的整段内容要等重试成功才能交互，点击其中任意位置会触发重试。

| 应用里的写法 | 变化 | 处理 |
| --- | --- | --- |
| 自己写的按钮调用 `kxedMarkdown` 的 `insert($refs.mdEditor, '**', '**', 'wrap')` | 改为 `insert($event)` | 标记写到按钮的 `data-kxed-md-before`、`data-kxed-md-after`，方式写到 `data-kxed-md-mode`（`wrap`、`line`、`block`） |
| 测试断言渲染出来的 `{active:0}`、`open=!open`、`reveal=!reveal`、`$set('$section...')` 等文本 | 换成组件方法 | 改断言，折叠路径读 `data-kxed-fold` |
| 自己写的 `x-data="{open:true}"` 等内联状态，或 `kxedPicker` 作用域里的 `open = true` | 不受影响 | 无 |

## 最低浏览器版本

`kxed-livecell` 页面最低支持下面的版本。

| 浏览器 | 最低版本 |
| --- | --- |
| Chrome、Edge | 129 |
| Safari | 18.4 |
| Firefox | 133 |

更低版本的浏览器可能出现弹出层错位或样式失效。升级前用访问日志或统计数据确认你的用户浏览器不低于这组版本。说明见[浏览器要求](../../crates/livecell/docs/LIVECELL.md#浏览器要求)。

## 部署前如何判断能否继续

1. **先核对配置**。对同一套启动参数运行 `./app config check`，再用 `./app config show` 看实际值。收发邮件的配置按[三个子段](../../crates/plugins/docs/MAIL.md#配置)迁移。多副本或拆分 `web`/`worker` 时，先按[四种拓扑与切换](SCALING.md#四种进程拓扑组合与切换)核对 `server.multi_process`、共享存储与 `database.auto_migrate`。外部服务连通性另行测试。
2. **验证旧数据能读写**。在隔离副本打开已有表，核对同一业务键能否读回。对旧任务和事件按标识核对处理结果。若旧版升级后新增了框架托管表迁移记录（如 `m20261221_000001_kxed_session_tables`），回退至不含这些迁移文件的旧二进制前需先核对并处理对应 `seaql_migrations` 记录。事务取消后先查[回滚状态](../guide/33-transaction-timeout.md)，再决定是否重试。
3. **先判断协议能否混跑**。授权快照必须两端都支持流式 `pull_delta`。清单注册兼容旧单帧调用，不能据此推断快照兼容。另按[恢复手册](../../deploy/RECOVERY.md)判断集群是否需要整批替换。
4. **恢复前检查写入**。尚未发停机信号时可[解除任务预排空](OPERATIONS.md#任务排空与恢复)。已经写过新格式数据时，先在副本验证旧程序能否读回，再选择回退程序或恢复数据。

[全部特性](../reference/CAPABILITIES.md) · [未发布变更](../../CHANGELOG.md#unreleased) · [操作指南](README.md)
