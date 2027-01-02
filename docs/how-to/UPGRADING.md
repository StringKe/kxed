# 从 0.0.19-alpha 升级到当前源码

先在应用的 `Cargo.lock` 核对 `kxed` 的来源。`v0.0.19-alpha` 标签与当前工作区沿用同一个版本号，发布包里没有标签之后添加的接口。只维护发布版的项目请配套阅读[该标签的文档](https://github.com/StringKe/kxed/tree/v0.0.19-alpha/docs)。

| 要核对什么 | 看哪里 |
| --- | --- |
| 依赖写法、特性名、HTTP 层、后端行为、前端 npm 包和账户数据 | 本篇 |
| 用 Fly 与 SDUI 写的页面代码、组件缺省值 | [升级页面代码](UPGRADING-PAGES.md) |
| 应用自己的 CSS 与脚本、依赖页面结构的测试、浏览器版本 | [升级样式与脚本](UPGRADING-STYLES.md) |

## 在独立项目试用当前源码

在应用的 `Cargo.toml` 中使用 git 依赖，锁定提交和升级的办法见[依赖怎么写](../guide/01-start.md#依赖怎么写)。下面以验证码为例，改用其他能力时替换 `features`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["auth-otp"] }
```

要与仓库测试使用同一套[本地补丁](../../third_party/README.md)，在应用工作区的根清单合并下面四项。应用自己的工作区不会自动继承依赖仓库的补丁。已有同名补丁时先核对来源和版本，避免误换整个依赖树。

```toml
[patch.crates-io]
sqlx-core = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
sqlx-sqlite = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
object_store = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
rquickjs-sys = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
```

在独立副本更新应用的锁文件并审阅差异，再运行以下命令。`source` 应以 `git+https://github.com/StringKe/kxed.git` 开头。若 `source` 指向注册表，检查应用里是否有另一个版本的 `kxed`。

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
| `draw` | `utils-draw` | 从 [`kxed::utils::draw`](../reference/DRAW.md) 调用，移除原插件接线 |
| `utils-id`、`utils-compression` | `kxed::id` 和 `kxed::utils::codec` 默认可用 | 移除旧特性声明。解压时按[工具包说明](../../crates/utils/README.md)指定输出大小上限。HTTP 响应压缩另选 `compression` |
| `utils-all` | 按需选择 `utils-crypto`、`utils-draw` 和默认模块 | 对照[工具包清单](../../crates/utils/Cargo.toml)逐项核对原来的调用 |
| `utils-algo-graph`、`utils-crypto-rsa`、`utils-crypto-pq` | 当前主包没有同名开关 | 先定位实际依赖的算法和类型，再决定应用侧替代实现。仅移除特性名无法迁移这些调用 |

旧版的 `device-update` 与 `ip-update` 会连带开启对应的识别功能。只选 `client-meta-update` 时无法导入 `kxed::plugins::client_meta::ClientMetaPlugin`。同时更新设备规则和 IP 库时，把 `client-meta` 和 `client-meta-update` 一起写入应用清单。注册 `ClientMetaPlugin` 与 `HttpClientPlugin` 后，分别验证规则加载和下载失败时旧数据是否仍可用。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["client-meta", "client-meta-update"] }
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

## 框架一致性与行为语义变更

为了修正错误行为、统一各模块的规则，下面这些接口或默认行为改了，调用方会受影响。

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
| `MeshScopeError` | 新增 `#[non_exhaustive]` 标记 | 对 `MeshScopeError` 做穷尽 `match` 的调用处补上通配分支 |

## 统一身份的配置与钩子

用了 `IdentityPlugin` 的应用按下面四项自查。

**删掉没有作用的配置键。** `[identity]` 下的 `anti_enumeration`，以及 `identity.policy.realms.<realm>` 下的 `default_locale`、`default_timezone`、`allowed_redirect_origins` 已删除。配置里还给它们赋值时，启动报 `unknown typed field` 并指出键名。

- 自查：在配置文件和部署环境里搜这四个键名，环境变量形如 `KXED__IDENTITY__ANTI_ENUMERATION`。在 Rust 代码里搜对 `IdentityConfig`、`RealmConfig` 这几个字段的赋值。
- 修改：直接删除，写成空数组的行也删掉。OAuth provider 的 `allowed_redirect_origins`、`fly.default_timezone` 和 `i18n.default_locale` 是另外的键，保留。

**删掉 `totp.required_for_roles`。** 按角色强制两步验证没有实现，以前配了也不拦任何登录。现在非空即启动失败。

- 自查：搜 `required_for_roles`。
- 修改：删除该配置。要对所有账号的密码登录强制 TOTP，用热开关 `require_mfa_all`。只对部分角色强制时，由应用自己在登录后检查。

**改掉建号与注销的事务钩子。** `IdentityHooks::on_user_created_in_tx` 和 `on_user_erased_in_tx` 从来没有被调用，现在已删除，覆写它们的实现会编译失败。原来写在里面的逻辑一直没有执行，升级时要核对业务档案表是否缺行、已注销账号的个人资料是否还在。

- 自查：搜 `on_user_created_in_tx` 和 `on_user_erased_in_tx`。
- 修改：用 `handle.events().subscribe(..)` 订阅事件，或在插件事件总线上按 `IdentityEvent::event_name()` 返回的名字订阅。注册（含后台开户、导入、OAuth 与验证码自动建号）发 `IdentityEvent::UserCreated`。匿名化注销发 `UserErased`，软删发 `UserDeleted`。建游客账号不发 `UserCreated`，转正时发 `GuestUpgraded`。
- 限制：事件在账号写入之后发出，不在同一事务里，回调失败不会回滚，进程退出时可能丢。必须同事务写档案时，用 `SqlIdentityStore` 的 `*_in_tx` 方法放进应用自己的事务。注销前要拦截的校验仍用 `before_erase_user`。

**核对 Realm 级 `re_registration`。** 以前写在 `identity.policy.realms.<realm>.identity_rules` 各类型规则里的 `re_registration` 不生效，删号后再注册只看全局规则。现在依次取被删账号所属 Realm 的规则、全局规则、`erasure.default_re_registration`，取第一个写了的值。Realm 规则没写这个字段时沿用全局值。

- 自查：搜配置里 `realms.` 下的 `re_registration`，以及代码里写进 `RealmConfig::identity_rules` 的规则。用 `IdentityRule::username_default()` 构造的规则自带 `Forbid`。
- 修改：值不是想要的行为时删掉或改掉。升级前已经删除的账号也按新策略判定，库里已有的再注册锁不会回填。升级前按全局 `Forbid` 软删的账号仍占着原标识。
- 代码里直接调用 `IdentityPolicy::re_registration_policy_for` 的，在最前面补上被删账号的 `realm_id`。

## 紧急吊销与游客清理按 Realm 生效

**紧急吊销会一并吊销 API key。** `emergency_revoke_realm` 以前只下线会话，该 Realm 用户名下的 API key 还能用。现在有效的 key 在同一事务里置为已吊销，不能恢复。其他 Realm 不受影响。改密码、重置两步验证仍不影响 key。

- 自查：在代码和应急手册里搜 `emergency_revoke_realm`、`revoke_realm_all_before`，列出该 Realm 里用 API key 的脚本与机器账号。
- 修改：应急步骤里补上「重新签发 key 并更新调用方」。原来在后面逐个调 `revoke_api_key` 的代码可以删掉。返回值仍是受影响的用户数，不含 key 的数量。
- 自己调用 `issue_api_key` 的，单独处理 `IdentityError::Conflict`：签发途中账号被停用、改密或吊销时，刚建的 key 会被吊销并返回这个错误，重试即可。

**过期游客按各 Realm 自己的天数清理。** 以前的清理任务用 `default_realm` 的 `expire_cleanup_days` 删除全部 Realm 的游客。现在任务遍历 `identity.policy.realms` 里的每个 Realm 和 `default_realm`，各用各的天数，写 `0` 的不清理。Realm 没有自己的 `sessions` 配置时，沿用 `identity.policy.sessions` 的天数。

- 自查：对 `<前缀>_users` 执行 `SELECT realm_id, COUNT(*) FROM <前缀>_users WHERE kind = 'guest' GROUP BY realm_id`，与 `identity.policy.realms` 的键和 `identity.default_realm` 对照。库里有、配置里没有的 Realm 不再被清理，游客会一直累积。
- 修改：要继续清理的 Realm 写进 `identity.policy.realms`，或由应用定时调用 `purge_expired_guests(realm, batch_size)`。
- 逐个核对每个 Realm 的 `expire_cleanup_days`，缺省是 30 天。以前 `default_realm` 写 `0` 时，所有 Realm 都不清理；升级后其他 Realm 按自己的天数开始物理删除，要保留的写成 `0`。为了迁就别的 Realm 而调长的 `default_realm` 天数可以改回来。

**自己实现了 `IdentityStore` 的应用要改方法签名。** 不改会编译失败。

- 自查：搜 `impl IdentityStore for` 和 `purge_expired_guests`，包括测试替身。
- 修改：`purge_expired_guests` 的第一个参数加 `realm_id: &'a str`，转发给内层存储的照传。自己写查询的加上 `realm_id` 条件，不能删到其他 Realm 的游客。直接调用 `SqlIdentityStore::purge_expired_guests_in_tx` 的，在 `tx` 后面补上 Realm。
- `revoke_realm_all_before` 签名没变，但自己写的实现要在同一事务里把该 Realm 的有效 API key 置为 `revoked`、写 `revoked_at`、清空 `lookup_hash`。这一条编译器不会提醒。

## 路由授权声明在启动时检查

`Router::require_route_auth_decls()` 以前不会让应用启动失败，也看不到组和域名组里的路由。现在有路由缺声明时，应用启动失败，[配置预检](../reference/CONFIGURATION.md#配置预检)也不通过。没有调用它的应用，只看下面表格的后三行。

**先列出缺声明的路由。** 下面的步骤不启动服务，也不连数据库。旧版本列不全，要在升级分支上做。

1. 搜一遍应用，确认有没有开严格检查：

   ```bash
   rg -n 'require_route_auth_decls' --glob '*.rs'
   ```

2. 新建分支，把 `kxed` 升到新版本并编译。`group` 等闭包里写的 `require_route_auth_decls()` 会编译失败，移到 `App::routes` 闭包的顶层。

3. 列出全部缺声明的路由。没有输出表示这一项通过：

   ```bash
   cargo run --locked -- config check --json |
     jq -r '.errors[] | split("; ")[] | select(contains("HTTP route"))'
   ```

4. 本机没有完整配置时，预检会先停在配置错误上。把登记路由的代码提成一个函数，用测试列出，不需要配置：

   <!-- 不编译：register_routes 是应用自己登记路由的函数，App::routes(register_routes) 用的是同一个 -->
   ```rust,ignore
   #[test]
   fn every_route_declares_its_authorization() {
       let mut router = kxed::http::Router::new();
       register_routes(&mut router);
       if let Err(errors) = router.validate_route_auth_decls() {
           panic!("{}", errors.join("\n"));
       }
   }
   ```

   这条测试看不到 `App::http_router` 另外挂进来的路由，那部分以第 3 步为准。

**再按报错和搜索结果修改。**

| 搜什么 | 现在的行为 | 修改 |
| --- | --- | --- |
| 报错里的路径。带 `host "..."`、`hosts [..]`、`host_from_config(..)`、`host_pattern "..."` 前缀的在对应的域名组里 | 组内、嵌套组和域名组的路由都要声明 | 在闭包里那条路由后面写 `.action(..)`、`.action_id(..)` 或 `.public("理由")` |
| `nest_http(`、`merge_http(`、`map_http(` | 挂进来的每个路径都要声明，报错里方法显示为 `*` | 在这次调用后面紧跟一条声明，它覆盖挂进来的全部路径。子树里要求不同时拆成几次挂载 |
| `http_router(`，参数是 `CoreRouter` | 同上，但它后面写不了声明 | 改成 `.routes(\|router\| { router.merge_http(core.reset_fallback()).action_id("..."); })`。`GrpcRoutes` 不用改 |
| 紧跟在 `group`、`host`、`ws`、`fallback`、`nest_http`、`merge_http`、`map_http` 后面的 `.public(`、`.action(`、`.action_id(`、`.with_auth_decl(` | 以前会悄悄标到更早的一条路由上。现在前四个报启动错误，后三个标记挂进来的路径 | 把声明移到它该标记的路由后面，再核对那条更早的路由自己的声明对不对 |
| `route_auth_decls()` | 清单多出组、域名组和挂载的路由，域名组的路径不以 `/` 开头 | 导出权限表的代码要接受这些行。按行数断言的测试要改 |
| `.resource(` 后面的声明 | 以前只标记最后一个动作，现在标记这次登记的全部动作 | 各动作要求不同时，改用 `route` 逐条登记 |

声明只用于检查和导出，不拦请求。补 `.public(..)` 之前先确认这条路由真的可以匿名访问。清单不包含哪些入口见[声明授权意图](../reference/HTTP.md#声明授权意图)。

## 删号、签发 key 与改 PIN 要求近期验证

挂载了统一身份标准路由的应用要改前端。用 `without_routes()` 且没有自己构建 `IdentityRoutes` 的应用，只看后三项。

**三个路由先要近期验证。** `POST /api/auth/account/delete`、`POST /api/auth/api-keys`，以及账号已有 PIN 时的 `POST /api/auth/pin/set`，在当前会话没有近期验证时返回 403，错误码 `recent_auth_required`。有效期取 `identity.policy.sessions.recent_auth_ttl_secs`，缺省 600 秒。首次设置 PIN 不受影响，没有绑定已验证手机或邮箱的游客也可以直接删除账号。游客签发 API key 也会被拒，要先转正。

- 自查：在前端、客户端和接口测试里搜 `account/delete`、`api-keys`、`pin/set`。
- 修改：收到 `recent_auth_required` 时弹出确认框，调用 `POST /api/auth/recent-auth/confirm`，成功后重发原请求。设过密码的传 `password`，开了两步验证的传 `totp_code`。
- 两样都没有的账号传 `otp_code` 和 `identity_id`。验证码由应用投递：在自己的发码接口里接受 `recent_auth` 用途，调用 `send_otp(OtpPurpose::RecentAuth, ..)`，把返回的 `code` 发到用户绑定的手机或邮箱。`identity_id` 取自 `GET /api/auth/me`，只能选 `verified` 为 `true` 的。
- 有用户只绑定了第三方账号、没有已验证的手机和邮箱时，见[近期验证的做法](../../crates/plugins/docs/IDENTITY.md#改密两步验证和近期验证)。
- 多实例部署时，确认请求和随后的操作要落到同一实例。
- 在代码里直接调用 `delete_or_erase_account`、`issue_api_key`、`set_withdrawal_pin` 的不受影响，由应用自己决定何时检查。

**添加登录手段也要近期验证。** `POST /api/auth/totp/begin`、`POST /api/auth/passkey/register`（发起与完成两步），以及开了 `allow_self_service_identities()` 时的 `/identities/bind`、`/identities/unbind`、`/identities/primary`，在账号有密码、两步验证或已验证的手机、邮箱时，同样返回 403 `recent_auth_required`。一样都没有的账号可以直接调用。

- 自查：在前端、客户端和接口测试里搜 `totp/begin`、`passkey/register`、`identities/`。
- 修改：处理方式与上一项相同。只用验证码登录的用户，要先有能投递 `recent_auth` 验证码的接口，才能开两步验证。

**未验证的手机和邮箱不能重置密码。** `POST /api/auth/password/reset` 遇到没有验证过的标识返回 404，与账号不存在相同。标准注册路由建出的邮箱标识是未验证的，它本来也不能用于密码登录。

- 自查：搜 `password/reset`，并在 `<前缀>_user_identities` 里查 `verified_at` 为空的手机与邮箱。
- 修改：确认归属后，调用 `bind_identity` 并传 `verified: true`，原来那一行会改成已验证。

**来源会话失效后，换票作废。** `exchange_session_ticket` 与 `POST /api/auth/session/exchange` 现在核对签发票据的会话。它已登出、过期或被吊销时，返回 `InvalidChallenge`，路由返回 401。

- 自查：搜 `issue_session_ticket`、`session/ticket`。
- 修改：先换票再登出来源会话。

**提现 PIN 连续输错会等待。** `verify_withdrawal_pin` 以前不限次，现在连续输错 `credentials.withdrawal_pin.max_failures` 次（缺省 5）后返回 `IdentityError::RateLimited`，路由返回 429 并带 `Retry-After`。

- 自查：搜 `verify_withdrawal_pin`、`pin/verify` 和 `max_failures`。
- 修改：调用方单独处理 `RateLimited`，不要当成 PIN 错误，也不要当成服务故障。`max_failures` 写成 `0` 会启动失败，改为 1 以上。应用自己做的限次可以删掉。多实例下可试次数按实例数放大，要严格限次的保留应用那一层。

**试动态码和恢复码也受账户退避限制。** `verify_totp_or_recovery_for_user`、`complete_totp_challenge` 在退避期内返回 `RateLimited`，对应 `/recent-auth/confirm`、`/totp/disable`、`/mfa/verify` 和 `/required-action/complete` 返回 429。前端在这几处按 `Retry-After` 提示稍后再试。开了两步验证的账号，密码验对不再清零失败数，要等动态码或恢复码验对。

## 第三方登录与 Passkey 要注册验证器

这是安全修复。此前统一身份的标准路由不核对第三方登录和 Passkey 的结果是否属实，外部身份与 Passkey 的核对结果都来自请求。挂载了标准路由，且 `credentials.oauth.enabled` 或 `credentials.passkey.enabled` 为 `true`（缺省就是 `true`）的应用都受影响，应尽快升级。

- 自查：`IdentityPlugin` 没有调用 `without_routes()`，或代码里自己构建了 `IdentityRoutes`，就是挂载了标准路由。再搜 `complete_oauth_login`、`finish_passkey_register`、`finish_passkey_login` 和 `login_with_telegram`，自己的 handler 若把请求里的身份直接传进去，也受影响。
- 不受影响：只用 Fly 后台自带的 Passkey 与单点登录，或 `without_routes()` 且没有调用上面这些方法。
- 暂时不能升级时：把 `identity.policy.credentials.oauth.enabled` 和 `identity.policy.credentials.passkey.enabled` 都设为 `false` 并重启。应用自己签发的会话和密码登录不受影响。
- 升级后核对存量：在 `<前缀>_user_identities` 查 `verified_source` 为 `oauth_trusted` 的行，在 `<前缀>_user_credentials` 查 `credential_type` 为 `passkey` 的行，对照提供商和业务记录。来历不明的，停用账号或撤销凭据，再用 `emergency_revoke_realm` 吊销会话与 API key。

**没有验证器就不挂载。** 标准路由的 `/oauth/{provider}/start`、`/oauth/{provider}/callback`、`/passkey/register` 和 `/passkey/login` 在没有注册验证器时返回 404，也不再匿名放行。

- 修改：用 `IdentityPlugin::with_oauth_verifier` 和 `with_passkey_verifier` 注册。默认实现是 `OAuthClientVerifier`（特性 `auth-oauth`）与 `WebauthnPasskeyVerifier`（特性 `auth-passkey`），写法见[接入第三方登录与 Passkey](../../crates/plugins/docs/IDENTITY.md#接入第三方登录与-passkey)。直接构建 `IdentityService` 的，在它上面调用同名方法。
- 用 `RouteSlot` 换掉了这几个端点的应用照常挂载，但 handler 要自己核对身份。

**请求与响应格式变了。** 前端和接口测试要跟着改。

| 位置 | 改成 |
| --- | --- |
| OAuth 回调请求体的 `profile` | 传提供商跳回的 `code`，与 `state` 一起提交 |
| Passkey 发起时的 `state_json`、`user_id` | 不再接收。发起登录不再返回某个账号的凭据 id |
| Passkey 发起的响应 | `challenge_id`、`options`、`expires_at`，`options` 交给 `navigator.credentials` |
| Passkey 完成时的 `credential_id_b64`、`passkey_json`、`sign_count`、`new_sign_count` | 改为 `credential`，即浏览器返回的 `PublicKeyCredential` JSON |
| `/otp/verify` 与 OAuth 回调的响应 | 开了两步验证的账号返回 `status` 为 `challenge_required` 的挑战，与 `/login` 相同，再走 `/mfa/verify` |

**服务方法的签名变了。**

- `complete_oauth_login`、`login_or_register_with_otp`、`login_with_telegram` 返回 `LoginOutcome`，要处理 `Challenge`。
- `OAuthCallbackInput` 换成 `code`、`state`、`csrf_cookie_value`。`OAuthProviderProfile` 不能再由应用构造或反序列化，只能在验证器里得到。
- `start_passkey_register(user_id)` 与 `start_passkey_login(realm_id)` 去掉了第二个参数，后者不再是 `async`。两者都返回 `PasskeyStartOutput`。
- `TelegramVerifyInput::VerifiedProfile` 已删除，传原始的登录数据，由框架验签。`login_with_telegram` 需要特性 `auth-oauth`。

**验证码登录只认已验证的手机和邮箱。** 遇到 `verified_at` 为空的标识，`/otp/verify` 返回 401。

- 自查：在 `<前缀>_user_identities` 里查 `verified_at` 为空的手机与邮箱。
- 修改：确认归属后，调用 `bind_identity` 并传 `verified: true`。

**旧 Passkey 能否继续使用。** 只有经 `webauthn-rs` 登记、`passkey_json` 是它的 `Passkey` 记录的凭据能通过 `WebauthnPasskeyVerifier`。标准路由只支持可发现凭据，存不进验证器的旧凭据要重新登记。

## 旧 Fly 账户表迁到统一身份表

旧版 Fly 账户把用户名和密码哈希直接存在 `<前缀>_users`。当前版本改用[统一身份](../../crates/plugins/docs/IDENTITY.md)的表，新版本启动时不会自动搬数据。用过旧版账户表的部署，要在启动新版本服务之前运行一次 `migrate_legacy_fly`。

迁移函数由应用自己调用。写一条[应用命令](../guide/04-commands.md#写一条命令)最合适，因为运行 `./app <command>` 不触发自动建表。先用 `dry_run` 看报告，它只读不写。

<!-- 不编译：放在应用命令的 run 方法里，前缀换成旧账户表当时的前缀 -->
```rust,ignore
use kxed::plugins::identity::migrate::{
    LegacyFlyMigrateOptions, LegacyFlyTables, migrate_legacy_fly,
};

let tables = LegacyFlyTables::with_prefix("app")?;
let db = ctx.db()?;
let options = LegacyFlyMigrateOptions {
    dry_run: true,
    ..Default::default()
};
let preview = migrate_legacy_fly(&db, &tables, &options).await?;
```

`scope_key` 是用户名的唯一范围，登录时按同一个值查找账户。默认规则是全库唯一，对应 `global`，也是这一项的缺省值。用户名规则改成按 Realm 唯一时，写 `realm:<realm_id>`；改成固定范围时，写规则里的 `key`。已经按 `default` 迁过、旧账户登录不了的库，把 `<前缀>_user_identities` 里用户名标识的 `scope_key` 改成 `global`。

1. 备份数据库。
2. 运行 `dry_run`。`detected_legacy` 为 `true` 表示认出了旧表。核对 `users_migrated`、`tenants_migrated`、`memberships_migrated` 与旧表行数。
3. 把 `dry_run` 改为 `false` 再运行。旧的用户、租户和成员表改名为 `<原名>_legacy_fly_bak`，数据写入同名新表，显示名写入 `<前缀>_user_profiles`。
4. 启动新版本，用一个旧账户验证密码、动态码和租户角色。原来停用的账户仍是停用状态。
5. 确认无误后，备份表由你决定保留多久。框架不删除它们。

- 前缀必须与新版本实际使用的前缀一致。单独安装 `IdentityPlugin` 时，它来自 `identity.table_prefix`。
- MySQL 与 TiDB 上改表名和建表不在事务里。若中途失败，再次运行会返回错误：备份表里有账户，新用户表缺失或一个都没有。这时删掉新建的用户、租户和成员表，把备份表改回原名，再重新运行。PostgreSQL 与 SQLite 整个过程在一个事务里。
- 旧部署配过 `fly.accounts.totp_key` 时继续用 `FlyAccountPlugin`，它会读这个键。单独的 `IdentityPlugin` 只用 `app.key`，解不开那批动态码密钥。
- 旧版第三方绑定表与通行密钥表另用 `migrate_legacy_oauth_identities`、`migrate_legacy_passkeys` 导入。两者可重复运行，报告里的 `skipped_unresolved` 是跳过的行数，原因是找不到对应用户，或第三方平台名不认识。`migrate_legacy_oauth_identities` 的最后一个参数也是唯一范围，要与该平台标识规则的范围一致。

## 部署前如何判断能否继续

1. **先核对配置**。对同一套启动参数运行 `./app config check`，再用 `./app config show` 看实际值。收发邮件的配置按[三个子段](../../crates/plugins/docs/MAIL.md#配置)迁移。多副本或拆分 `web`/`worker` 时，先按[四种拓扑与切换](SCALING.md#四种进程拓扑组合与切换)核对 `server.multi_process`、共享存储与 `database.auto_migrate`。外部服务连通性另行测试。
2. **验证旧数据能读写**。在隔离副本打开已有表，核对同一业务键能否读回。对旧任务和事件按标识核对处理结果。若旧版升级后新增了框架托管表迁移记录（如 `m20261221_000001_kxed_session_tables`），回退至不含这些迁移文件的旧二进制前需先核对并处理对应 `seaql_migrations` 记录。事务取消后先查[回滚状态](../guide/33-transaction-timeout.md)，再决定是否重试。
3. **先判断协议能否混跑**。授权快照必须两端都支持流式 `pull_delta`。清单注册兼容旧单帧调用，不能据此推断快照兼容。另按[恢复手册](../../deploy/RECOVERY.md)判断集群是否需要整批替换。
4. **恢复前检查写入**。尚未发停机信号时可[解除任务预排空](OPERATIONS.md#任务排空与恢复)。已经写过新格式数据时，先在副本验证旧程序能否读回，再选择回退程序或恢复数据。

[全部特性](../reference/CAPABILITIES.md) · [未发布变更](../../CHANGELOG.md#unreleased) · [操作指南](README.md)
