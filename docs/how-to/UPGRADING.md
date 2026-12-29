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
