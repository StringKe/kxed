# 产品规格

从[能力与 Cargo 特性](CAPABILITIES.md)确认编译条件，从本页查调用语义。包的注册方法和配置默认值分别见[插件手册](../../crates/plugins/docs/README.md)和[配置参考](CONFIGURATION.md)。

| 查什么 | 章节 |
| --- | --- |
| 环境和支持范围 | [能力边界](#11-能力边界) · [进程能力](#10-n1n1-和进程能力) |
| 应用入口与命令 | [依赖](#2-应用依赖和入口) · [退出码](#命令的两档与退出码) · [公开导出](#公开名字与-prelude) |
| 注册和执行 | [App](#3-app-组合根) · [插件](#31-plugin-系统) · [请求](#4-入站执行模型) |
| 网络协议 | [RPC](#42-对外传输-_rpc) · [HTTP](#51-http) · [WebSocket](#52-websocket) · [TCP 与 UDP](#6-业务-tcp-和业务-udp) |
| 跨进程调用 | [任务和事件](#7-taskresult-dispatch-和-event) · [名字与兼容性](#712-跨进程名字与改名) |
| 失败与退出 | [HTTP 错误](#apperr-与错误响应) · [重试](#121-跨能力调用一览) · [生命周期](#13-生命周期) |

## 1. 产品定义

kxed 将网络服务、任务和事件编译到同一个可执行文件。增加实例时，业务函数签名和错误类型保持不变。节点发现、消息传输和归属计算由运行时处理。

### 1.1 能力边界

| 场景 | 框架提供 | 应用负责 |
| --- | --- | --- |
| 接口 | [Procedure](PROCEDURE.md) 的类型校验、REST 路由和 RPC 调用 | 声明访问条件、业务校验和幂等键 |
| 原生协议 | [HTTP](HTTP.md)、[WebSocket](WEBSOCKET.md)、TCP 和 UDP | 自定义帧的编解码、身份验证和重连 |
| 存储 | [数据库](../../crates/plugins/docs/SEAORM.md)、[缓存](../../crates/plugins/docs/CACHE.md)、[搜索](../../crates/plugins/docs/SEARCH.md) | 数据模型、事务范围、备份和恢复 |
| 协议桥接 | [独立 JSON-RPC](../../crates/plugins/docs/RPC-JSONRPC.md)、[gRPC](../../crates/plugins/docs/RPC-GRPC.md)、[MCP](../../crates/plugins/docs/RPC-MCP.md) | 确定可用方法、调用者身份和协议错误格式 |
| 认证 | [会话与令牌](../../crates/plugins/docs/AUTH.md)、可选 `auth-oauth`、`auth-oauth-provider`、`auth-otp` 和 `auth-passkey` | 账户表、登录流程、凭据托管与找回 |
| 授权 | `AuthPlugin` 使用 Cedar 判定动作和资源 | 定义策略，在读取、写入和分页前[检查权限](../../crates/plugins/docs/AUTHZ.md) |
| 跨站身份 | [第三方登录](../../crates/plugins/docs/OAUTH.md)、[授权服务端](../../crates/plugins/docs/OAUTH-PROVIDER.md)、[权限同步](../../crates/plugins/docs/AUTH-SYNC.md) | 区分签发方和资源端，核对受众、站点、授权和吊销状态 |
| 消息与回调 | [待发消息](../../crates/plugins/docs/OUTBOX.md)、[通知](../../crates/plugins/docs/NOTIFY.md)、[Webhook](../../crates/plugins/docs/WEBHOOK.md) | 在不确定外部服务是否已执行时，先查回执再决定是否补发 |
| 异步工作 | [Task](../../crates/runtime/docs/TASK.md)、Cron 和 [Event](../../crates/runtime/docs/EVENT.md) | 选择投递保证，防止重复执行产生副作用 |
| 在线状态 | [Presence](../../crates/runtime/docs/PRESENCE.md) 定位连接，[Resident](../../crates/runtime/docs/RESIDENT.md) 串行处理同一实体的消息 | 恢复内存状态，处理断线和迟到写入 |
| 运行期设置 | `SettingsPlugin` 管理设置组和[功能开关](../../crates/plugins/docs/FEATURES.md) | 定义默认值、覆盖范围和管理权限 |
| 客户端 | [Web SSR](../../crates/plugins/docs/WEB-SSR.md)、[资源分发与撤销](../../crates/plugins/docs/DELIVERY.md) | [宿主](../../clients/README.md)负责接入原生调用、确认启动与恢复可用版本 |
| 部署 | Linux 生产部署，macOS 与 Linux 开发，Windows 核心包编译检查 | [选择部署方式](../how-to/OPERATIONS.md)，遵守[平台和容量限制](LIMITS.md) |

单集群最多 32 个活实例。现有连接不会迁到其他进程。框架不协调跨节点分布式事务，也不保存普通内存事件的历史。部署和加密选项见[安全说明](../../SECURITY.md)。

#### 服务端界面（Livecell 与 Fly）

[Livecell](../../crates/livecell/README.md) 管理页面状态和局部更新，SDUI 提供组件，Fly 提供管理后台。页面权限与写入授权都要验证。

#### 协议与数据格式

| 接口 | 行为 |
| --- | --- |
| [OpenAPI](../guide/22-openapi-http-client.md) | 普通路由使用 `#[utoipa::path]`。Procedure 自动生成 RPC 和 REST 路径，流元素写入 `x-kxed-stream`，订阅另生成 `/asyncapi.json` |
| WebSocket | `App::ws_with_protocols` 协商子协议。直接挂载 `kxed::http::ws::WsUpgrade` 不计入框架连接配额 |
| [上传](../../crates/core/src/handler/multipart/README.md) | `FileRule` 检查文件大小、字段数和前 8 KiB 的类型特征。超限返回 413（`file_too_large` 或 `too_many_fields`），类型不符返回 422（`validation_failed`，规则 `file_type`） |
| 分页 | 页码模式的 `meta` 包含 `page`、`per_page`、`total`、`last_page`。游标模式返回 `limit`、`next_cursor`、`has_more` |
| 游标 | 最长 2048 字节的 base64url JSON 数组，只编码，不校验完整性。参数错误时响应包含 `parameter` |
| 死信 | `TaskService::dead_letters` 的 `limit` 为 1 至 256。`task dead list --json` 输出 `{items, next}`，各项包含 `id`、`name`、`failed_at_ms`、`code` 和 `message` |
| 命名路由 | 普通参数拒绝 `/`、`.` 和 `..`。通配段 `{*rest}` 可以包含斜杠，但不能包含空段或点段 |

读写出错时查[错误码](ERRORS.md)。配置和数据面说明见[集群配置](CONFIGURATION.md#集群一致键)、[缓存](../../crates/plugins/docs/CACHE.md)、[数据库迁移](../../crates/plugins/docs/SEAORM.md#业务表迁移)与[多语言](../../crates/plugins/docs/I18N.md)。

## 2. 应用依赖和入口

在外部项目使用发布版。编写插件时按需加入 `kxed-core` 和 `kxed-plugins`，它们和主包重导出的是同一组 Rust 类型。

```toml
[dependencies]
kxed = "0.0.19-alpha"
```

第三方插件的注册和生命周期见[插件开发](../../crates/core/docs/PLUGIN.md)。

SemVer 兼容性承诺仅覆盖逐名列出的公开 API，以下两类不作兼容承诺：

- **通配符重导出（glob re-export）**：`kxed::plugin`（转出 `kxed_core::plugin::*`、`RouteInfo`、`RouteKind`、`StatSections`、`ManagementRoutes`、`ExtraHttpListeners`、`HttpListenerBindPolicy`、`HttpListenerService`、`RegisteredHttpListener`）、`kxed::testing`（转出 `kxed_core::testing::*`）与 `kxed::tokio`（转出 `::tokio::*`），其变动跟随上游源 crate。
- **`#[doc(hidden)]` 内部桥接项**：如 `kxed::__private`，仅供过程宏生成代码调用，业务代码严禁直接引用。

服务进程的入口统一使用 `#[kxed::main]`：

```rust,no_run
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello\n" }));
        })
        .run()
        .await
}
```

`#[kxed::main]` 自建多线程 Tokio 运行时执行 `async fn main`，并在 `run()` 返回后设置 2 秒阻塞线程池收尾上限，防止卡死的 `spawn_blocking` 拖住进程退出（见[第 13 节](#13-生命周期)）。不启动 `App` 的独立小工具或单测可写 `#[kxed::tokio::main]` 或 `#[kxed::tokio::test]`（自动补齐 `crate = "kxed::tokio"`，免显式依赖 tokio）。`kxed::Result<T>` 专供入口函数使用，不放入 prelude 以免遮蔽标准库 `Result<T, E>`。

### 命令行分发与输出

`#[kxed::main]` 固定要求签名为 `async fn main() -> kxed::Result<()>` 并捕获进程命令行参数，交由 `run()` 或 `supervise()` 分发：

- **服务模式与子命令模式分流**：无参数、仅传全局选项或首参为 `serve` 时启动常驻服务；否则按 clap 命令树（内建命令加本应用可见的 `#[derive(Command)]`）执行单次运维命令后退出（`supervise()` 在命令成功时返回 `None`，失败返回 `kxed::app::Exit`）。
- **未标 `#[kxed::main]` 时的保护**：测试中未标该宏直接调 `run()` 时不走命令分发；若进程参数恰好命中已注册命令名，框架拒绝误起服务，在 stderr 提示补上 `#[kxed::main]` 并以 64 退出。测试代码内调命令请用 `App::call(argv)`。
- **全局选项**：支持 `--json`（结果输出单份 JSON，报错向 stderr 写 `{"error":{"code","message","exit"}}`）、`--color <auto|always|never>`、`--env <name>`、`--config-dir <DIR>`、`--env-file <PATH>`（[选择配置来源](CONFIGURATION.md#来源与优先级)）、`-v` / `-vv`（提日志级别至 info / debug，对 `serve` 同样生效且优先于 `RUST_LOG`）、`-h` 与 `-V`。将 `--json` 或显式 `--color` 传给 `serve` 会以 64 退出。

命令输出流与终端安全转义规则如下：

- **标准流职责分离**：stdout 仅输出结构化结果，日志与报错一律写 stderr（命令进程默认日志级别为 `warn`）。
- **文本表格与 JSON 映射**：文本表格无边框、列间距两空格；`--json` 下表格输出为对象数组（时间戳列统一命名为 `*_ms`），分页结果固定为 `{items, next}`，单结果命令同样输出键值对象（如 `task cancel` 输出 `{id, cancelled, status}`、`--foreign-format` 输出 `{cancelled}`、`--all` 输出 `{cancelled, more}`；`cron run` 输出 `{schedule, task_id}`；`task dead purge` 输出 `{purged, more}`）。
- **终端转义注入防护**：文本模式下所有控制字符与 Unicode 双向控制符一律替换为 `U+FFFD`（表格单元格与 `Output::Value` 连换行和制表符也一并替换），防止恶意存储内容向运维终端注入 ANSI 序列或伪造表格行。

破坏性命令（`task cancel`、`task dead purge`、`notify dead purge`、`down`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh`、`db seed`、`db rekey`、`feature reset`、`search outbox purge`、`auth session revoke`、`fly user password`、`fly user disable`、`fly user delete`、`fly member remove`、`fly totp import`、`fly totp reset`、`rollups refresh`、`rollups crash reset`）受二次确认保护（括号清单由 `docs-check` 逐项核对，完整用法见 [运维命令教程](../guide/04-commands.md#内建命令)）：

- **交互式终端确认**：打印环境名与完整命令（实现 `Command::target` 的命令还会回显解析后的具体实体，如 `(user 2 "alice")`），清空预输入缓冲后不回显等待键入 `y`，答否打印 `Cancelled.` 并以 1 退出。
- **非交互管道与密钥读取**：非终端环境必须显式传 `--force`，否则以 64 退出；改密命令在终端先确认再无回显读新密码（管道下带 `--force` 从 stdin 读首行），`fly totp import` 同样从 stdin 读密钥。

批量分页、中途打断与缺省登记诊断规则如下：

- **统一分页约定（`kxed::command`）**：`--limit` 默认 64、上限 256；`--all` 单轮上限 10000 行；存在下一页时才返回 `next` 供 `--after` 续传；首页为空输出 `No <things>.`，翻页为空输出 `No more <things>.`。
- **死信重放与中途打断 `Output::interrupted`**：`task dead retry` 固定输出 `old_id`、`new_id`、`error` 三列，存在重投失败行时以 1 退出（`Output::failed`）。批量重放或清理做到一半遇存储故障时，先向 stdout 刷出已完成部分，再向 stderr 写错误并按故障类别给退出码（如 503 对应 69）。`Output`、`Cell`、`CommandTier`、`ArgKind`、`RouteKind` 均为 `#[non_exhaustive]`。
- **未注册组件与参数名诊断**：命令依赖的组件未注册时返回 422 并以 1 退出（`migration_not_registered`、`seeder_not_registered`、`seeder_not_found`、`search_sync_not_registered`、`auth_guards_not_registered`、`auth_store_not_registered`、`auth_accounts_not_registered`、`session_store_not_registered`、`fly_accounts_not_registered`、`database_connection_missing`）；`--name` 或 `--guard` 传了不存在的名字时以 64 退出并列出合法候选。
- **跨节点统计 `stat --remote`**：`--json` 输出 `{nodes: [{node, stat, error}], total}`，`total` 汇总各可达节点的在途请求、连接、本地在线数、Resident 实例与邮箱深度、Task 队列深度，并对版本号、集群在线数与存活节点数去重成数组（数组长度大于 1 即代表节点间视图未收敛）；文本模式逐节点一行并附 `TOTAL` 汇总行。

### 命令的两档与退出码

判断子命令需要哪些资源，先看它是否启动本应用的插件。

- **离线档**　不启动应用插件，不绑定服务端口。`about`、`ai describe`、`ai create`、`ai docs show`、`ai page plan`、`routes`、`config check`、`config show`、`event list`、`resident list` 和 `help` 使用声明或配置。`credentials show`、`credentials update`、`setup` 和 `service` 各自读写所需资源。`stat --remote` 会访问目标进程的管理端点 `/stat`，连接失败可返回退出码 69。
- **启动档**　不带 `--remote` 的 `stat` 虽然只读，也要启动本应用的插件。框架按[第 2.1 节](#21-命令进程)裁剪掉公开监听与后台 worker 后拉起全部 Plugin，执行命令体后逆序停机。收到 SIGINT/SIGTERM 时回滚或停机并以 130 退出，卡住时第二次信号以 1 强退；命令体成功但停机收尾报错时先输出 stdout 结果再以 1 退出。

命令按所属 Plugin 自动裁剪可见性：标有 `#[command(owners = [P])]` 的命令仅在 `App` 注册或声明了 `P` 时出现在帮助中（手工调用未注册插件的命令会附 `note: "migrate up" belongs to SeaOrmPlugin, which this app does not register`）；命令路径重名冲突时以 70 退出并在 `config check` 报错。

| 退出码 | 触发条件与分类含义 |
|---|---|
| `0` | 执行成功（含 `--help` 与 `--version`） |
| `1` | 常规业务 `AppErr`；`Output::failed` 部分失败；交互确认答否；命令完成但停机收尾失败（stderr 以 `command "<name>" completed` 开头）；停机期间收到第二次中断信号 |
| `64` | 未知子命令（附相近拼写建议）、`usage_error`、参数越界或名称不存在、缺少必填互斥参数、非终端执行破坏性命令漏传 `--force` |
| `69` | 存储或远程节点不可用：503 或 `NotExecuted` 类错误、`stat --remote` 存在失联节点、命令进程缺少共享 Task 存储（code `task_shared_storage_required`） |
| `70` | 命令路径注册冲突，或命令体发生 panic |
| `78` | 配置加载或预检失败：`config check` 为 FAIL、命令体抛出 `ConfigError`，以及启动阶段的插件配置、依赖图、公网暴露或进程内存储分裂拦截 |
| `130` | 启动期或执行期收到 SIGINT / SIGTERM，已回滚或停机（启动期中断不执行命令体） |

`--json` 模式下错误对象的 `code` 优先取 `AppErr` 机器码，框架级错误分别映射为 `usage`、`config`、`command_conflict`、`panic`、`interrupted`、`cancelled`、`unavailable` 或 `error`。

命令钩子与自省命令补充细节：

- **破坏性命令生命周期**：严格按「解析参数 -> 非终端无 `--force` 直接退 64 -> 启动插件 -> `check(&self, ctx)` -> 交互端 `target(&mut self, ctx)` 并提示确认 -> `run`」顺序推进，`target` 将查到的唯一标识写回自身字段防止并发改名误删。
- **`routes` 与 `about` 输出**：`routes --json` 返回 `{items, unlisted_plugins, unexpanded_mounts}`；`about` 的 `task_storage` 显示实际后端协议、`custom` 或 `not opened`，并同步输出 `fabric_topology`、`fabric_discovery_mode` 与 `fabric_membership_backend`。

### 公开名字与 prelude

从 `kxed::` 根路径导入下列类型、宏和依赖。模块表列出推荐导入路径、对应手册和所需特性。同一个定义也可能从 `prelude` 或插件模块导出。

| 类别 | 名字 |
|---|---|
| 类型 | `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure`（trait 与 derive 同名）、`TraceContext` |
| 宏 | `main`、`dispatch`、`task`、`event`、`on`、`resident`、`handles`、`query`、`mutation`、`subscription`、`command_group`、`username_or_id_command` |
| SeaORM 属性宏 | 开启下列任一 SeaORM 驱动后可用 `#[kxed::audit]`、`#[kxed::tenant]` 和 `#[kxed::lock_version]`。它们与对应的模块同名 |
| 依赖 crate | `bytes`、`garde`、`metrics`、`serde`、`serde_json`、`tracing` |

其余名字按模块查找。下表和 prelude 表中的「SeaORM 驱动」指 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`。单独开启 `seaorm-migration`、`seaorm-time` 或 `seaorm-decimal` 不会提供数据库连接和门面模块。主包特性与插件的对应关系见[能力表](CAPABILITIES.md)。

| 模块 | 公开名字 |
|---|---|
| `kxed::app`<br>[启动与停机](../../crates/kxed/README.md) | `Running`、`Supervised`、`PluginSet`、`AddrFile`、`AppCtxAccess`、命令失败的 `Exit` |
| `kxed::command`<br>[编写命令](../guide/04-commands.md) | `Cell`、`Command`（trait 与 derive）、`CommandArg`、`CommandProcess`、`IntoRow`、`Output`、`Record`、`Table`、`usage_error`、`USAGE_CODE`，分页列表命令的 `PAGE_LIMIT`、`MAX_PAGE_LIMIT`、`MAX_RUN_ROWS`、`assert_page_limits`、`page_of`、`empty_page`，读密码与密钥的 `prompt_password`、`prompt_secret`（终端上不回显，管道下读 stdin 第一行）；登记组说明的宏 `kxed::command_group!` 与声明「用户名或 `--id`」参数组的 `kxed::username_or_id_command!` 在根路径 |
| `kxed::config`<br>[配置加载](CONFIGURATION.md) | `ConfigLoader`、`ConfigRepository`、`ConfigSection`（trait 与 derive）、`ConfigError`、`ConfigSources`、`EnvironmentOrigin`、`Secret`、`SecretString`、`ExposeSecret`、`config_schema_error`、预检报告 `ConfigReport`、`DeclaredName`、`NameKind` |
| `kxed::http`<br>[HTTP 服务](HTTP.md) | `AppCtxSite`、`Router`、`CoreRouter`、`State`、`RouteGroup`、`MethodRoute`、`IntoMethodRoute`、资源路由的动作表 `ResourceRoutes` 与 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`、`any`、`on`、`serve`、`MethodFilter`、`StatusCode`、`Method`、`Uri`、`Version`、`HeaderMap`、`HeaderName`、`HeaderValue`、`Extensions`、`Request`、`Response`、`Body`、`BodyDataStream`、`BodyLimit`、`BodyLimitLayer`、`BodyLimitError`、`DEFAULT_BODY_LIMIT`、`BoxError`、`Bytes`、`ConnectInfo`、`MatchedPath`、`OriginalUri`、`to_bytes`、`RequestContext`、`RequestOrigin`、`HttpDrainSignal`、`HttpListenerBindPolicy`、`HttpListenerService`、`AssetManifest`、`EmbeddedAsset`、`EmbeddedAssets`、`TrailingSlashPolicy`、`TrailingSlashLayer`、`TrailingSlashService`<br>多站点策略（`SitePolicy`、`SiteAuthPolicy`、`SiteSessionPolicy`、`SiteSessionCookieOverride`、`SiteSameSite`、`SiteSecurityPolicy`、`SiteCsrfPolicy`、`SiteLocalePolicy`、`SiteTemplatePolicy`）<br>页面元信息（`PageHead`、`HeadAlternate`、`HeadPreload`、`OpenGraph`、`TwitterCard`、`ArticleJsonLd`、`SoftwareJsonLd`、`serialize_json_ld`、`escape_json_ld_raw`）<br>按来源计数的聚合函数 `source_prefix`，浏览器与 Markdown 协商判定 `accepts_html`、`accepts_markdown` 与站内回跳地址校验 `local_return_path`（上限 `MAX_RETURN_PATH_BYTES`）<br>列表响应 `Collection`、`PageMeta`、`PageLinks`、`Cursor`<br>带弱 ETag 的 JSON 响应 `Etagged`<br>只出现在类型里的作用域标记 `Grouped` 与 `TopLevel`<br>子模块 `header`、`middleware`、`range`、`request`、`response`、`router`、`uri`、`ws`、`pwa`（`WebManifest`、`ManifestIcon`、`ManifestShortcut`、`ManifestScreenshot`、`ManifestRelatedApplication`、`service_worker_response`）<br>`seo`（`RobotsTxt`、`AI_TRAINING_BOTS`、`AI_SEARCH_BOTS`、`LlmsTxt`、`LlmsSection`、`LlmsLink`、`strip_html_comments`、`EtaggedMarkdown`、`llms_response`、`XRobotsTag`、`XRobotsTagLayer`、`XRobotsTagService`、`SpaHeadInjector`、`SpaInjection`、`inject_spa_html`、`SPA_HEAD_PLACEHOLDER`、`SPA_STATE_PLACEHOLDER`）<br>`sitemap`（`SitemapWriter`、`SitemapIndexWriter`、`SitemapUrl`、`SitemapAlternate`、`SitemapImage`、`ChangeFreq`、`SitemapError`、`MAX_SITEMAP_URLS`、`MAX_SITEMAP_BYTES`）、`sse` 与 `extract`（`Json`、`Path`、`Query`、`Form`、`PageQuery`、`CursorQuery`、`ClientIp`、`RequestOrigin`、`RequestScheme`、`PeerAddr`、`RawRequestUri`、`HostCaptures`、`IdempotencyKeyHeader`、`Accepts`、`Extension`、`RawPathSegments`、`RawQuery`、`FromRequest`、`FromRequestParts`、`OptionalFromRequest`、`OptionalFromRequestParts`、`rejection`，feature 下的 `Multipart`、`MultipartError`、`FileRule`、`FormPart`、`FilePart`、`Valid`、`ValidationRejection`、`FieldViolation`、`validation_error`） |
| `kxed::net`<br>[连接与消息](../../crates/kxed/src/protocol/README.md) | `Ws`、`WsExt`、`WsFrame`、`WsRoutes`、`ConnectionSink`、`Socket`、`Msg`、`Topic`、`Conn`、`EventCx`、`FromConn`、`Route`、`ChannelParams`、`CloseReason`、`ConnectionId`、`Tcp`、`TcpService`、`TcpClient`、`TcpClientSession`、`TcpSessionWriter`、`TcpClientOptions`、`TcpReconnectPolicy`、`TcpFrameCorrelator`、`TcpSubmitOutcome`、`TcpLateResponse`、`TcpClientError`、`Udp`、`UdpService`、`UdpRpcClient`、`UdpRpcCodec`、`UdpRpcOptions`、`UdpRpcError`、`Uid`<br>子模块 `codec`（tokio-util 的 `Decoder`、`Encoder`、`LengthDelimitedCodec`、`LinesCodec`、`BytesCodec`、`AnyDelimiterCodec`） |
| `kxed::identity`<br>[身份识别](../../crates/plugins/docs/AUTH.md) | `Identity`、`IdentitySet`、`Guard`、`GuardName`、`Authenticated`，写进 Task 与 Resident payload 的发起人身份 `TaskIdentity`（`identity.for_task()` 返回），错误 `IdentityError`、`IdentitySetError`、`GuardNameError` |
| `kxed::error`<br>[错误处理](ERRORS.md) | `FailureClass`、`CallRetry`、`Retried`、`Reject`、`call_failure_error_of`、`AfterSideEffect`、`SideEffectFailure`、`ErrorBody`、`ErrorFormatter`、`ErrorFormatCtx`、`ErrorSurface`、`OperationId`、`SharedErrorFormatter`、`apply_http_error_formatter`、`apply_scoped_http_error_formatter`、`resolve_operation_id` |
| `kxed::dispatch`<br>[分发调用](../guide/15-dispatch.md) | `DispatchError` |
| `kxed::fabric`<br>[节点通信](../../crates/runtime/docs/FABRIC.md) | 可插拔节点发现与成员面扩展点：`PeerDiscovery`、`StaticPeerDiscovery`、`SeedDiscovery`、`MulticastDiscovery`、`StorageDiscovery`、`StorageDiscoveryClient`、`DiscoveryCtx`、`DiscoveryCancel`、`PeerSink`、`FabricDiscoveryMode`、`MembershipBackend`、`MembershipTermination`、`ChitchatMembership`、`StaticMembership`、`StaticPeer`、`FabricMembershipBackend`、`LivePeer`、`LivePeerSnapshot`、`GossipMetricsSnapshot`、`NodeId`、`ProcessCapabilities`、`ProcessRole`、`TaskAdmissionGates` |
| `kxed::presence`<br>[在线连接](../../crates/runtime/docs/PRESENCE.md) | `AppCtxPush`、`AppCtxPresence`、`Broadcast`、`PushError`、`BroadcastError`、`TopicMembers`、`TopicMembersError`，服务端订阅 topic 的 `TopicSubscription`（`ctx.subscribe_topic(..)` 的返回值）、按 Event 名过滤并解码的 `TopicEvents` 与其消息 `TopicMessage`，丢帧时的码 `TOPIC_LAGGED`，成员跟踪的 `TopicPresence`（`ctx.topic_presence(..)` 的返回值）与其成员 `PresenceMember` |
| `kxed::event`<br>[事件订阅](../../crates/runtime/docs/EVENT.md) | `AppCtxEvent`、`Event`、`Emit`、`EmitError`；capability 层的 `EventService` 不经 facade 导出，自定义 assembly 直接依赖 `kxed-runtime` |
| `kxed::resident`<br>[常驻对象](../../crates/runtime/docs/RESIDENT.md) | 声明与上下文（`Resident`、`ResidentCtx`、`Handles`、`DeclaredResident`、`DeactivateReason`、`OwnershipToken`）<br>调用（`AppCtxResidents`、`ResidentRef`、`ResidentId`、`ResidentCallFuture`、`ResidentNotifyFuture`）<br>服务与观测（`ResidentService`、`PlacementWatch`、`PlacementMetricsSnapshot`、`ResidentMetricsSnapshot`）<br>错误（`ResidentCallError`、`ResidentError`、`ResidentIdError`） |
| `kxed::procedure`<br>[接口契约](PROCEDURE.md) | 契约与登记（`Procedure`、`ProcedureDescriptor`、`ProcedureKind`、`ProcedureRegistration`、`ProcedureReturn`、`OutputShape`、`Access`、`Position`、`Delivery`、`HttpMethod`、`HttpRoute`、`LayerUse`、`LayerKey`、`ProcedureLayer`、`ProcedureLayers`、`ProcedureBind`、`ErrorCode`、`error_code`、`error_codes`、`procedures`、`public_list`、`public_rpc_paths`、`matches_public_http`、`matches_public_rpc_or_asset`、`find`、`describe_metrics`）<br>调用与会话（`AppCtxProcedures`、`SystemCall`、`Session`、`CallRequest`、`CallMeta`、`Caller`、`Credential`、`Origin`、`Capabilities`、`Connection`、`IdentityResolution`、`BearerResolution`、`RecentAuthVerifier`、`CONFIRMATION_HEADER`）<br>输入输出、错误码与上限（`Id`、`WithId`、`ListInput`、`OptionsInput`、`FilterRule`、`FilterOp`、`FilterMatch`、`FilterValue`、`SortDirection`、`SortKey`、`Streamed`、`StreamElement`、`WireOutput`、`WireItem`、`Frame`、`TaskRef`、`UploadRef`、`UploadService`、`UploadTicket`、`STREAM_BUFFER`、`MAX_FILTER_IN_VALUES`、`MAX_FILTER_RULES`、`MAX_PER_PAGE`、`MAX_SEARCH_CHARS`、`APP_ERROR`、`AUTHENTICATION_EXPIRED`、`AUTHENTICATION_UNAVAILABLE`、`AUTHZ_RECHECK_EVERY`、`AUTH_PASSWORD_CONFIRMATION_REQUIRED`、`FORBIDDEN`、`INVALID_JSON`、`NOT_FOUND`、`RATE_LIMITED`、`TRANSPORT_UNSUPPORTED`、`UNAUTHORIZED`、`UPLOAD_INVALID`、`UPLOAD_VERIFIER_NOT_REGISTERED`、`VALIDATION_FAILED`）<br>订阅与可靠推送（`AppCtxPublish`、`EventName`、`EventRegistration`、`EventStream`、`SnapshotRead`、`TopicBus`、`SharedTopicBus`、`TopicEvent`、`ReliablePush`、`SharedReliablePush`、`Replay`、`REPLAY_LIMIT`、`TOPIC_LAGGED`）<br>内置传输与放置（`ProcedurePlugin`、`ProcedureTransportEndpoint`、`RpcConfig`、`RpcEndpoint`、`RpcState`、`ProcedurePlacement`、`RemoteProcedures`、`document`、`placement_conflict`、`CLIENT_SCRIPT`、`RPC_CLIENT_PATH`、`RPC_PREFIX`、`RPC_WS_PATH`，以及 `procedure-client` feature 下的 `Placement`、`RpcRouter`） |
| `kxed::task`<br>[后台任务](../../crates/runtime/docs/TASK.md) | 后台 Procedure 的查询与取消（`task_status`、`task_cancel`、`TaskRefInput`、`TaskView`、`TaskViewFailure`）<br>上下文与声明（`TaskCtx`、`MapCtx`、`ReduceCtx`、`NormalTask`、`MapTask`、`MapReduceTask`、`TaskSpec`、`TaskMode`、`TaskOrigin`、`ChildKey`、`ChildOutcomeOf`、`MapChildOutcome`、`MapReport`）<br>中间件（`TaskMiddleware`、`TaskNext`、`TaskFuture`）<br>提交（`AppCtxTasks`、`Submit`、`RetryPolicy`、`IdempotencyKey`、`TaskPriority`、`TaskAffinity`、`CancellationToken`、`AtTrigger`、`AfterTrigger`、`InstanceTrigger`）<br>句柄与服务（`TaskHandle`、`TaskId`、`IntoTaskId`、`TaskStatus`、`TaskOutcome`、`TaskResult`、`TaskFailure`、`TaskInfo`、`TaskBacklog`、`TaskService`、`CancelOutcome`、`PendingCancelReport`、`RetentionWarnings`）<br>死信（`DeadLetter`、`DeadLetterFailure`、`DeadLetterPage`、`DeadLetterQuery`、`DeadLetterCursor`、`DeadLetterReplay`、`DeadCensus`）<br>队列控制、互斥、唯一键与限额（`QueueState`、`Exclusive`、`ExclusivePolicy`、`Unique`、`UniquePolicy`、`UniqueConflict`、`TaskRate`）<br>批次进度（`BatchProgress`）<br>Cron（`CronSchedule`、`IntoCronSchedule`、`CronHandle`、`CronScheduleId`、`IntoCronScheduleId`、`CronScheduleInfo`、`CronSchedulePage`、`CronScheduleRow`、`CronMisfire`、`CronOverlap`、`CronOccurrence`、`CronOccurrenceId`、`CronOccurrenceCursor`、`CronCancelOutcome`）<br>错误（`TaskSubmitError`、`TaskOutputError`、`TaskLookupError`、`TaskControlError`、`TaskStatusError`、`TaskKeyError`、`TaskOptionsError`、`ResultReadError`、`MapEmitError`、`QueueControlError`、`TriggerError`、`ParseTaskIdError`、`ParseDeadLetterCursorError`、`CronScheduleError`、`CronControlError`、`CronLookupError`、`CronReadError`、`CronReconcileError`、`CronTriggerError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`），动态表名 `TaskTables`<br>子模块 `storage` |
| `kxed::maintenance`<br>[维护模式](../../crates/kxed/src/protocol/http/maintenance/README.md) | 维护模式：`Maintenance`、`MaintenanceError`、`MaintenanceSnapshot`，读写经 `ctx.tasks()?` 的 `maintenance()` 与 `set_maintenance(..)`，见 [TASK 第 8 节](../../crates/runtime/docs/TASK.md#8-死信优先级与队列分组) |
| `kxed::limits`<br>[容量与上限](LIMITS.md) | 框架的上限、下限与缺省常量 |
| `kxed::grpc`<br>[gRPC 接入](../../crates/plugins/docs/RPC-GRPC.md)<br>`grpc` | `GrpcRoutes`、`ctx`、`status`、`grpc_code_of` |
| `kxed::crypto`<br>[签名与加密](../../crates/core/src/crypto/README.md) | `Crypto`、`CryptoError`、`Signer`、`SignatureError`、`AppKey`、`AppKeyRing`、`AppConfig`、`AppCtxCrypto`、`Cookies`、`ScopedCookies`、`Cookie`、`SameSite`、`CookieLayer`、`slugify_app_name`、`is_valid_app_slug`、`format_cookie_name`、`format_prefixed_name`、`MAX_APP_NAME_BYTES`、`MAX_APP_SLUG_BYTES`、`require_signature`、`VerifiedWebhook`、`Webhook`、`WebhookScheme`、`WebhookSecretError`、`WebhookConfigError`、`WebhookSource`、`WebhooksConfig`、`WEBHOOK_TOLERANCE` 等，见[加密与签名](#加密与签名) |
| `kxed::tenant`<br>[租户隔离](../guide/05-database.md#按租户隔离数据) | `CurrentTenant`、`tenant_route`、`TenantId`、`TenantSource`、`TenantRoute`、`TenantRouteService` 与错误码常量 `TENANT_MISMATCH`、`TENANT_REQUIRED`；启用 SeaORM 驱动时是 SeaORM plugin 的 `tenant` 模块，另有 `TenantScoped`、`insert_in`、`update_in`、`update_many_in`、`delete_in` 与写入 builder 的返回类型 `TenantInsert`、`TenantInsertMany`、`TenantUpdateMany`，同名属性宏 `#[kxed::tenant]` 声明租户列 |
| `kxed::lock_version`<br>[乐观锁](../../crates/plugins/docs/SEAORM.md)<br>启用 SeaORM 驱动 | SeaORM plugin 的 `lock_version` 模块：`LockVersion`、`update_checked`、`VERSION_CONFLICT`，同名属性宏 `#[kxed::lock_version]` 声明版本列；乐观锁一律写这条根路径，`kxed::plugins::seaorm::lock_version` 是同一个模块 |
| `kxed::report`<br>[错误上报](../../crates/core/src/report/README.md) | `ErrorReporter`、`ErrorEvent`、`ErrorOrigin` 与上报设置不合法时的 `ReportingError`；reporter 只经 `App::report_errors` 注册，见 [错误上报合同](../../crates/core/src/report/README.md) |
| `kxed::fs`<br>[原子替换单个文件](../../crates/utils/README.md#原子替换单个文件) | 异步写入用 `atomic_write`，分块写入用 `AtomicFile`。提交时用 `Durability` 选择是否同步文件。 |
| `kxed::utils`<br>[通用工具](../../crates/utils/README.md) | [工具库](../../crates/utils/README.md) 提供 `id`、`money`、`url`、`codec`、`col`、`fs`、`time`、`text`、`algo`、`retry`、`net`、`redact`。常用类型有 `SnowflakeId`、`SnowflakeGenerator`、`Money`、`Currency` 和 `UrlBuilder`。 |
| `kxed::trace`<br>[请求追踪](../../crates/kxed/README.md) | 跨进程分布式链路追踪上下文：`TraceContext`、`TRACE_CONTEXT_LEN`、`current`、`instrument`、`CurrentHook`、`InstrumentHook` |
| `kxed::debug_trace`<br>[调试数据](../../crates/plugins/docs/DEBUG-BAR.md) | 插件自报全框架 trace 采集 SPI：`TraceContributor`、`TraceRegistry`、`TracePanelDescriptor`、`TracePanelCategory`、`TracePanelView`、`TracePanelAsset`、`TracePanelAssetKind`、`TraceColumnSpec`、`TraceColumnFormat`、`TraceEntry`、`TraceSeverity`、`TraceSummaryCard`、`TraceWarning`、`TraceGroupSummary`、`TraceSection`、`TracePanelSnapshot`、`TraceSpanRecord`、`TraceLogRecord`、`TraceThresholds`、`DebugTraceSession`、`DebugTraceLimits`、`DebugTraceSnapshot`、`DebugBarInjection`、`DebugBarSummary`、`redact`、`is_recording`、`current_session`、`current_injection`、`record`、`record_with`、`record_span`、`record_log`、`scope`、`propagate` |
| `kxed::view`<br>[视图与响应式](../../crates/view/README.md)<br>`view` | 前端视图与细粒度响应式运行时（整包重导出 `kxed-view`，整合 `kxed-view-core` 与 `kxed-view-macros` 的 `view!` 宏；Livecell 页面亦经 `kxed::plugins::livecell` 按需重导出） |
| `kxed::id`<br>[生成与部署](../../crates/utils/README.md#生成与部署) | `SnowflakeId`、`SnowflakeGenerator`、`init_node_id`、`next_id`、`PrefixedId`。与 `kxed::utils::id` 共用同一套定义 |
| `kxed::money`<br>[金额与币种](../../crates/utils/README.md#模块一览) | `Money`、`Currency`、`MoneyError`、`parse_minor_units_i64`、`parse_minor_units_i128`。与 `kxed::utils::money` 相同 |
| `kxed::url`<br>[构建 URL](../../crates/utils/README.md#模块一览) | `UrlBuilder`、`UrlError`、`default_port_for_scheme`。与 `kxed::utils::url` 相同 |
| `kxed::logging`<br>[日志与离线指标](../../crates/kxed/README.md#日志与离线指标) | `LoggingError`、`LogRotation`、`install_tracing_panic_hook`、`PanicHookGuard`、`PrometheusTextfile`、`render_prometheus_text` |
| `kxed::auth`<br>[授权契约](../../crates/plugins/docs/AUTHZ.md) | `AuthContext`、`AuthHandle`、`AuthzRequest`、`AuthzDecision`、`FilterPlan`。这些类型随主包提供。接入登录和会话时再查 `kxed::plugins::auth` |
| `kxed::audit`<br>[审计与历史](AUDIT.md) | `Actor`、`Stamp`、`current_actor`、`within_actor`、`within_request`。开启 SeaORM 驱动后保留这些类型和函数，增加实体审计能力及同名属性宏 |
| `kxed::tokio`<br>[异步入口](../../crates/kxed/src/tokio.rs) | 重新导出 Tokio。启动应用用 `#[kxed::main]`，单独使用异步运行时可用 `#[kxed::tokio::main]` 或 `#[kxed::tokio::test]` |
| `kxed::testing`<br>[测试工具](../../crates/kxed/src/testing/README.md)<br>`testing` | `TestConfigExt`（开启 `domain-events`）、`TestClient`、`TestRequest`、`TestResponse`、`TestCluster`、`TestWs`、`TestTcp`、`TestUdp` |
| `kxed::prelude`<br>[导出清单](../../crates/kxed/src/prelude.rs) | `use kxed::prelude::*;` 引入常用类型、宏和扩展 trait。实际可用的名字受特性控制，分类见下一张表 |
| `kxed::plugin`<br>[编写插件](../../crates/core/docs/PLUGIN.md) | `Plugin`、`PluginDeclaration`、`PluginId`、`PluginResult`、`RouteInfo`、`StatSections`、`HttpListenerService` |
| `kxed::plugins`<br>[插件目录](../../crates/plugins/README.md) | 内置插件按特性导出。下列各行列出子模块，应用从这些子模块导入具体的插件类型 |
| `kxed::plugins::analytics`<br>[数据分析](../../crates/plugins/docs/ANALYTICS.md)<br>`analytics` | 聚合与原生 SQL（`AnalyticsEngine`、`AnalyticsQuery`、`AnalyticsOrder`、`AnalyticsRows`、`ColumnMeta`、`ColumnRole`、`Comparison`、`Dimension`、`Having`、`Interval`、`Metric`、`RawQuery`、`DEFAULT_ANALYTICS_ROWS`、`MAX_ANALYTICS_ROWS`）<br>列式与数据湖引擎（`analytics-clickhouse` 下的 `ClickHouseConfig`、`ClickHouseEngine`、`ClickHouseOptions`；`analytics-lake` 下的 `LakeConfig`、`LakeEngine`、`LakeTable`、`TextMatch`、`TextMatchSetting`、`DEFAULT_LAKE_QUERY_TIMEOUT`、`MAX_LAKE_QUERY_TIMEOUT`） |
| `kxed::plugins::auth`<br>[认证与授权](../../crates/plugins/docs/AUTH.md)<br>`auth` | Plugin 与配置（`AuthPlugin`、`AuthConfig`、`AuthBackendKind`、`AuthGuard`、`AuthGuardConfig`、`AuthGuards`、`GuardPathConfig`、`StatefulAuthConfig`、`PasswordConfig`、`JwtConfig`、`JwtKeyConfig`、`JwtKeyMaterial`、`JwtAlgorithm`、`IdentityClaimConfig`、`AnonymousPaths`、`AnonymousRule`、`AuthPolicy`、`LoginPolicy`、`AuthCapability`、`LoginPageRegistration`、`AuthMetrics`、`AuthAudit`、`AuthKind`、`AuthOutcome`、`AuthStoreOrigin`、`UnavailableCause`）<br>Cedar 授权引擎与同步（`authn`、`engine`、`otp`、`sync`、`AppAuthzManifest`、`AppRoleManifestMaterializer`、`AppRoleMaterializeConfig`、`AuthSyncConfig`、`AuthSyncHub`、`AuthSyncMode`、`AuthSyncSpoke`、`AuthzAuditRow`、`AuthzAuditSink`、`AuthzDeltaSnapshot`、`AuthzInvalidationEvent`、`AuthzInvalidationFailure`、`AuthzInvalidationReport`、`CedarAuthorizer`、`DeactivatePrincipalReport`、`EntityStatus`、`EntityStore`、`ManifestMaterializer`、`ManifestStatusRequest`、`ManifestStatusResponse`、`MemoryAuthzAuditSink`、`MemoryEntityStore`、`PullDeltaRequest`、`RegisterManifestAck`、`RegisterManifestOpen`、`RoleTemplateManifest`、`SpokeManifestStatus`、`SqlAuthzAuditSink`、`SqlEntityStore`、`StoreDelta`、`StoredEdge`、`StoredEntity`、`StoredManifest`、`StoredPolicy`、`StoredPolicyTemplate`、`StoredTemplateLink`、`SubjectActiveCheck`、`TokenAbilityMap`、`TracingAuthzAuditSink`、`VerifyPatRequest`、`VerifyPatResponse`、`HubPatVerifier`、`AuthSessionsPatVerifier`、`parse_bearer_header`、`authz_audit_migrations`、`AUTHZ_AUDIT_LOG_TABLE`、`AUTH_EDGES_TABLE`、`AUTH_ENTITIES_TABLE`、`AUTH_MANIFESTS_TABLE`、`AUTH_POLICIES_TABLE`、`AUTH_POLICY_TEMPLATES_TABLE`、`AUTH_TEMPLATE_LINKS_TABLE`、`AuthzTables`、`MANIFEST_ENTITY_TYPE`、`MAX_MANIFEST_BYTES`、`MESH_METHOD_MANIFEST_STATUS`、`MESH_METHOD_VERIFY_PAT`；`mesh` feature 下另有 `map_mesh_pat_error`）<br>签发与会话（`AppCtxAuth`、`AuthSessions`、`AuthPrincipal`、`AuthSessionInfo`、`AuthSessionValidator`、`AlwaysValidSession`、`PersonalAccessTokens`、`IssuedToken`、`LoginOptions`、`RevokeScope`、`TokenScope`、`StoredAuthSession`）<br>登录页（`login_url`、回跳地址校验 `return_path`；`auth-session` feature 下 `AuthSessions` 另有 `take_intended`）<br>登录限流（`AuthRateLimiter`、`AuthRateQuotas`、`AUTH_SOURCE_QUOTA`、`AUTH_IDENTIFIER_SOURCE_QUOTA`、`AUTH_IDENTIFIER_QUOTA`）<br>存储（`AuthStore`、`SharedAuthStore`、`MemoryAuthStore`；`auth-redis` 下的 `RedisAuthStore`；SQL 特性下的 `SqlAuthStore`、`AuthTables` 与 `sea_orm`）<br>密码（`PasswordVerifier`、`PasswordCheck`、`PasswordVerifyError`、`argon2`）<br>近期重认证（`RecentAuth`、`require_recent_auth`、`RequireRecentAuth`、`RequireRecentAuthService`、`RECENT_AUTH_HEADER`、`RECENT_AUTH_SESSION_KEY`、`RECENT_AUTH_LIFETIME`、`RECENT_AUTH_QUOTA`、`PASSWORD_CONFIRMATION_QUOTA`）<br>TOTP 管理（`TotpSetup`、`TotpAccounts`、`TotpEnrollment`、`TOTP_SETUP_LIFETIME`、`RECOVERY_CODE_COUNT`）<br>两步登录（`LoginStep`、`TwoFactorLogin`、`PendingLogin`、`TwoFactorAccounts`、`StoredTotp`、`TotpSecret`、`TotpError`、`LOGIN_CHALLENGE_LIFETIME`、`TWO_FACTOR_QUOTA`、`TOTP_STEP_SECONDS`、`recovery_codes`、`hash_recovery_code`、`matches_recovery_code`）<br>OAuth2/OIDC 与第三方绑定（`auth-oauth` feature 下的 `OAuthClient`、`OAuthClientConfig`、`OAuthProviderConfig`、`AppleClientSecretConfig`、`AppleFormPostUser`、`AppleUserName`、`JwksCache`、`OAuthAuthorizationOptions`、`OAuthAuthorizationStart`、`OAuthPendingState`、`OAuthStoredState`、`OAuthStateStore`、`CacheOAuthStateStore`、`OAuthTokenResponse`、`OAuthUserInfo`、`OAuthIdentityProfile`、`OidcClaims`、`OidcDiscoveryDocument`、`OAuthIdentityLink`、`OAuthIdentityStore`、`MemoryOAuthIdentityStore`、`SqlOAuthIdentityStore`、`OAuthEmailMatch`、`OAuthError`、`TelegramLoginPayload`、`TelegramMiniAppUser`、`TelegramMiniAppData`、`pkce_s256_challenge`、`generate_apple_client_secret`、`generate_apple_client_secret_at`、`parse_apple_form_post_user`、`verify_telegram_login`、`verify_telegram_mini_app_init_data`、`verify_telegram_mini_app_data`、`can_auto_link_by_email`、`resolve_email_match`、`oauth_migrations`、`oauth_migrations_with_tables`、`OAuthTables`、`OAUTH_IDENTITIES_TABLE`、`APPLE_ISSUER`、`DEFAULT_APPLE_CLIENT_SECRET_LIFETIME`、`MAX_APPLE_CLIENT_SECRET_LIFETIME`、`DEFAULT_STATE_LIFETIME`、`DEFAULT_OAUTH_STATE_KEY_PREFIX`、`DEFAULT_OAUTH_USED_TTL`、`DEFAULT_JWKS_TTL`、`DEFAULT_JWKS_MIN_REFRESH_INTERVAL`、`DEFAULT_DISCOVERY_TTL`、`DEFAULT_CLOCK_SKEW`、`TELEGRAM_MAX_FUTURE_SKEW`）<br>Passkey / WebAuthn（`auth-passkey` feature 下的 `PasskeyConfig`、`PasskeyConfigError`、`PasskeyCredential`、`PasskeyStore`、`PasskeyStoreError`、`PasskeyTables`、`SharedPasskeyStore`、`MemoryPasskeyStore`、`is_valid_passkey_name`、`user_uuid_for_subject`、`DEFAULT_PASSKEYS_TABLE`、`MAX_PASSKEYS_PER_SUBJECT`、`MAX_PASSKEY_NAME_CHARS`，SQL 特性下另有 `SqlPasskeyStore`）、OAuth 2.1 / OIDC / Device Code 服务端（`auth-oauth-provider` feature 下的子模块 `provider`，含 `OAuthProviderPlugin`、`OAuthProviderService`、`OAuthProviderConfig`、`OAuthProviderError`、`OAuthSubjectSource`、`OAuthProviderStore`、`SigningKeySet`、`OAuthResourceLayer`、`OAuthBearer`）<br>认证事件（`AuthObserver`、`AuthEvent`）、`AuthError`、`jsonwebtoken`、`install_crypto_provider`、`RING_PROVIDER` |
| `kxed::plugins::batch_ingest`<br>[批量写入](../../crates/plugins/docs/BATCH-INGEST.md)<br>`batch-ingest` | 插件与服务（`BatchIngestPlugin`、`BatchIngestConfig`、`BatchIngestBackendKind`、`BatchIngestCapability`、`AppCtxBatchIngest`、`BatchIngestService`、`BatchIngester`、`BatchIngestMetricsSnapshot`、`BatchIngestError`、`batch_ingest_error_of`、`validate_pipeline_name`）<br>管道与按条回执及死信（`BatchPipelineSpec`、`BatchPipelineOptions`、`BackpressurePolicy`、`BatchSink`、`BatchOutcome`、`BatchItemOutcome`、`BatchFlushError`、`BatchRecordCodec`、`JsonRecordCodec`、`BatchDeadLetterSink`、`DeadLetterKind`、`DeadLetterPolicy`、`DeadLetterReason`）<br>本地磁盘 Spool（`DiskSpoolPipeline`、`DiskSpoolOptions`、`DiskSpoolMode`、`DiskSpoolRecord`、`DiskSpoolMetricsSnapshot`、`BatchDeliveryMode`、`JsonlDiskSpool`、`JsonlRecoveryReport`；`seaorm-sqlite` feature 下另有 `SqliteDiskSpool`）<br>默认值与指标常量（`DEFAULT_DRAIN_TIMEOUT`、`DEFAULT_FLUSH_INTERVAL`、`DEFAULT_INITIAL_BACKOFF`、`DEFAULT_MAX_BACKOFF`、`DEFAULT_MAX_BATCH_BYTES`、`DEFAULT_MAX_BATCH_ITEMS`、`DEFAULT_MAX_BUFFERED_BYTES`、`DEFAULT_MAX_BUFFERED_ITEMS`、`DEFAULT_MAX_RETRIES`、`DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT`、`DEFAULT_REDIS_CONSUMER_GROUP`、`DEFAULT_REDIS_KEY_PREFIX`、`DEFAULT_REDIS_POLL_INTERVAL`、`DEFAULT_REDIS_STREAM_MAX_LEN`、`DEFAULT_WAIT_TIMEOUT`、`METRIC_BUFFERED_BYTES`、`METRIC_BUFFERED_ITEMS`、`METRIC_DEAD_LETTER_TOTAL`、`METRIC_ENQUEUE_TOTAL`、`METRIC_FLUSH_DURATION_SECONDS`、`METRIC_FLUSH_TOTAL`），`batch-ingest-redis` feature 下另有 `FredStreamTransport`、`RedisAutoClaimReply`、`RedisBatchAddOutcome`、`RedisStreamEntry`、`RedisStreamEnvelope`、`RedisStreamPipeline`、`RedisStreamTransport`、`is_busygroup_error`、`parse_xautoclaim_value`、`parse_xreadgroup_value`、`stream_key_for_pipeline` |
| `kxed::plugins::cache`<br>[缓存与去重](../../crates/plugins/docs/CACHE.md)<br>`cache` | `CachePlugin`、`CacheConfig`、`CacheRedisConfig`、`CacheBackend`、`CacheBackendKind`、`CacheFuture`、`CacheTables`、`CacheCapability`、`AppCtxCache`、`Cache`、`CacheKey`、`CacheValue`、`CacheScope`、`CacheLocality`、`CacheLock`、`CacheLockRenewal`、`CacheUsage`、`CacheError`、`CooldownDeduper`、`SortedSet`、`TaggedCache`、`DEFAULT_ENTRIES_TABLE`、`DEFAULT_LOCKS_TABLE`、`DEFAULT_META_TABLE`、`DEFAULT_SORTED_SETS_TABLE`、`MAX_KEY_BYTES`、`MAX_TTL`、`TAG_GENERATION_TTL`、`WEBHOOK_PROCESSING_TTL`<br>另有 `cache-sql` feature 下的 `SqlCacheStore`、`SqlCacheBackend`、`cache_migrations`、`cache_migrations_for` 以及 `cache-http` feature 下的 `ResponseCache`、`ResponseCacheConfig`、`ResponseCacheLayer`、`ResponseCacheQueryMode`、`ResponseCacheService`、`response_cache`、`DEFAULT_RESPONSE_CACHE_TTL`、`DEFAULT_MAX_BODY_BYTES` <br>路由幂等层（`idempotency`、`IdempotencyConfig`、`IdempotencyConflict`、`IdempotencyConflictFormatter`、`IdempotencyFingerprinter`、`IdempotencyKey`、`IdempotencyKeyScopeExtractor`、`IdempotencyLayer`、`IdempotencyService`、`IDEMPOTENCY_OPERATION_ID_HEADER`、`DEFAULT_IDEMPOTENCY_TTL`、`DEFAULT_IN_FLIGHT_TTL`、`DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES`、`DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES`，通过 `Extension<IdempotencyKey>` 向下游透传键与 64 位时间有序 `operation_id`，支持自定义键作用域、自定义冲突响应与自定义业务指纹冲突钩子，错误码 `cache_idempotency_key_required`、`cache_invalid_idempotency_scope`、`cache_idempotency_body_too_large`、`cache_idempotency_in_flight_conflict`、`idempotency_conflict`、`cache_idempotency_response_too_large`、`cache_idempotency_store_unavailable`） |
| `kxed::plugins::consensus`<br>[一致性与选主](../../crates/plugins/docs/CONSENSUS.md)<br>`consensus` | 插件与配置（`ConsensusPlugin`、`ConsensusConfig`、`ConsensusMode`、`PeerConfig`、`ConsensusCapability`、`ConsensusHandle`、`ClusterStatus`、`NodeId`、`NodeRole`、`ConsensusError`）<br>引擎与状态机（`ConsensusEngine`、`RaftEngine`、`StandaloneEngine`、`StateMachine`、`KvStateMachine`、`KvCommand`、`KvQuery`、`KvQueryResponse`、`KvResponse`、`ClientRequestId`）<br>日志与快照（`LogStore`、`FileWalLogStore`、`LogEntry`、`EntryPayload`、`CommittedEntry`、`LogId`、`LogIndex`、`Term`、`VoteState`、`Snapshot`、`SnapshotMeta`）<br>传输（`ConsensusTransport`、`TcpConsensusTransport`、`ConsensusRpc`、`ConsensusRpcResponse`、`RpcHandler`）与子模块 `testing`（含 `FaultNetwork`、`InMemoryTransport`、`MemoryLogStore`） |
| `kxed::plugins::delivery`<br>[版本交付](../../crates/plugins/docs/DELIVERY.md)<br>`delivery` | `DeliveryPlugin`、`DeliveryConfig`、`DeliveryCapability`、`DeliveryHandle`、`AppCtxDelivery`、`DeliveryError`、`DeliveryEvent`、`DeliveryEventEmitter`、`DeliveryEventKind`、`DeliveryEventListener`、`DeliveryTablesError`、`DeliverySigningKey`、`BundleFormat`、`BundleRelease`、`NewBundleRelease`、`RuntimeRelease`、`NewRuntimeRelease`、`RuntimePlatformAsset`、`RuntimePatchAsset`、`PackRelease`、`NewPackRelease`、`PackManifest`、`SignedPackManifest`、`RevocationList`、`DeliveryManifest`、`DeliveryManifestBundle`、`DeliveryManifestPack`、`DeliveryManifestNotesEntry`、`SignedDeliveryManifest`、`TauriUpdaterManifest`、`TauriUpdaterPlatform`、`SparkleAppcastOptions`、`DeliveryRollout`、`rollout_bucket`、`DeliveryStore`、`DeliveryStoreFuture`、`MemoryDeliveryStore`、`DeliveryTables`、`sha256_hex`、`validate_app_id`、`validate_asset_file_name`、`validate_channel`、`validate_entry_path`、`validate_pack_id`、`validate_permission`、`validate_platform_target`、`verify_ed25519_signature`、`DEFAULT_DELIVERY_PREFIX`、`DEFAULT_DELIVERY_CHANNEL`、`DEFAULT_DELIVERY_BUNDLES_TABLE`、`DEFAULT_DELIVERY_RUNTIMES_TABLE`、`DEFAULT_DELIVERY_PACKS_TABLE`、`DEFAULT_DELIVERY_REVOCATIONS_TABLE`、`DEFAULT_DELIVERY_BLOBS_TABLE`<br>另有 `delivery-sql` 下的 `SqlDeliveryStore`、`delivery_migrations`、`delivery_migrations_with_tables` |
| `kxed::plugins::client_meta`<br>[客户端识别](../../crates/plugins/docs/DEVICE.md) · [IP](../../crates/plugins/docs/IP.md)<br>`client-meta-ip` 或 `client-meta-device` | 统一请求画像插件（`ClientMetaPlugin`、`ClientMetaConfig`、`ClientMetaCapability`）：`client-meta-ip` 子特性提供 `IpConfig`、`IpUpdateConfig`、`AppCtxIp`、`IpDatabase`、`IpInfo`（提取器）、`IpError`、`EdgeGeoOrigin`、`parse_edge_geo_headers`、`resolve_ip_info_with_edge_headers`、`require_country` / `RequireCountry` / `RequireCountryService`；`client-meta-device` 子特性提供 `DeviceConfig`、`DeviceUpdateConfig`、`AppCtxDevice`、`DeviceDetector`、`ClientHints`、`DeviceInfo`、`DeviceKind`、`DeviceTrafficClass`、`classify_traffic`、`classify_traffic_headers`、`BrandVersion`、`DeviceError`、规则与快照（`AppRuleSpec`、`BotRuleSpec`、`BrandGroupSpec`、`BrandModelSpec`、`BrowserRuleSpec`、`DeviceRuleSpec`、`OsRuleSpec`、`RuleReloadSummary`、`RuleSnapshot`）及上限常量（`DEFAULT_CACHE_CAPACITY`、`DEFAULT_MAX_RULES_BYTES`、`DEFAULT_MAX_UA_BYTES`、`DEFAULT_UPDATE_INTERVAL`、`DEFAULT_UPDATE_TIMEOUT`、`MAX_CACHE_CAPACITY`、`MAX_MAX_UA_BYTES`、`MAX_REGEX_PATTERN_BYTES`、`MAX_TOTAL_RULES`、`MIN_MAX_RULES_BYTES`、`MIN_MAX_UA_BYTES`）；`client-meta-update` 启用共享远程热更新引擎 |
| `kxed::plugins::cloudfront`<br>[CloudFront 多租户](../../crates/plugins/docs/CLOUDFRONT.md)<br>`cloudfront` | `CloudFrontClient`、`TenantSpec`、`TenantUpdate`、`Tenant`、`TenantDomain`、`CloudFrontETag`、`ManagedCertificateRequest`、`ManagedCertificateDetails`、`ValidationToken`、`ValidationTokenHost`、`ConnectionGroup`、`Invalidation`、`CloudFrontError`、`CloudFrontErrorKind`、`TenantFilter`、`TenantPage`、`DnsConfigurationCheck`、`CloudFrontKvsClient`、`KvsDescription`、`KvsPage` |
| `kxed::plugins::dns`<br>[DNS 记录与 AWS 签名](../../crates/plugins/docs/DNS.md)<br>`dns`、`dns-verify`、`aws-sigv4` | 记录写入（`DnsRecordClient`、`CloudflareConfig`、`Route53Config`、`AliDnsConfig`、`DnsRecordSpec`、`DnsRecordData`、`DnsRecordKey`、`DnsRecordType`、`DnsTtl`、`DnsAlias`、`DnsOwner`、`DnsConflictPolicy`、`DnsWriteOutcome`、`DnsDeleteOutcome`、`DnsError`、`acs3_sign`、`Acs3Request`、`Acs3Signature`）<br>核验（`DnsVerifier`、`DnsVerifyOptions`、`DnsVerifyTarget`、`DnsVerifyReport`、`DnsHop`、`DnsHopResult`、`DnsVerdict`）<br>AWS 签名（`AwsSigner`、`AwsCredentials`、`AwsSigV4Request`、`AwsSigV4Scope`、`AwsSigV4Body`、`AwsSigV4Options`、`AwsSigV4Headers`、`AwsSigV4Error`、`sign`） |
| `kxed::plugins::aws_sigv4`<br>[DNS 记录与 AWS 签名](../../crates/plugins/docs/DNS.md)<br>`aws-sigv4` | `AwsSigner`、`AwsCredentials`、`AwsSigV4Request`、`AwsSigV4Scope`、`AwsSigV4Body`、`AwsSigV4Options`、`AwsSigV4Headers`、`AwsSigV4Error`、`sign`、`AwsSigV4aSigner`（`aws-sigv4a`） |
| `kxed::plugins::domain_events`<br>[领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)<br>`domain-events` | 插件与服务（`DomainEventsPlugin`、`DomainEventsConfig`、`DomainEventsCapability`、`AppCtxDomainEvents`、`DomainEvents`、`DomainEventError`、`OutboxRelay`、`DomainEventDispatcher`、`SubscriptionRegistry`、`SubscriptionHandle`、`SubscriptionMode`）<br>存储与类型（`store`、`DomainEventStore`、`MemoryDomainEventStore`、`InboxCommit`、`InboxOutcome`、`InboxReceipt`、`InboxSkipReason`、`InboxStatsSnapshot`、`DomainEventEnvelope`、`DomainEventRoute`、`NewOutboxRecord`、`OutboxMeta`、`OutboxRecord`、`OutboxStatus`、`HistoryCursor`、`OutboxHistoryQuery`、`OutboxHistoryPage`、`MAX_HISTORY_QUERY_LIMIT`、`RelayTickReport`、`ReplayReport`、`ReplayRequest`、`VersionedKey`、`WatermarkRecord`、`WatermarkSnapshot`）<br>传输与常量（`DomainEventTransport`、`BridgedTransport`、`NoopTransport`、`WebhookBridge`、`MESH_TOPIC_EVENT`、`MESH_RPC_REPLAY`）<br>另有 `domain-events-sql` feature 下的 `SqlDomainEventStore`、`DomainEventTables`、`domain_events_migrations`、`domain_events_migrations_with_tables`、`insert_outbox_in_tx`、`insert_outbox_in_tx_with_table`、`insert_outbox_batch_in_tx`、`insert_outbox_batch_in_tx_with_table`、`DOMAIN_OUTBOX_TABLE`、`DOMAIN_INBOX_TABLE`、`DOMAIN_WATERMARK_TABLE`，以及 `domain-events-mesh` feature 下的 `MeshDomainEventTransport` |
| `kxed::plugins::http_client`<br>[出站 HTTP](../../crates/plugins/docs/HTTP-CLIENT.md)<br>`http-client` | `HttpClientPlugin`、`HttpClientConfig`、`HttpClientCapability`、`AppCtxHttp`、`HttpClient`、`HttpRequest`、`HttpResponse`、`Method`、`HttpClientError`、`MAX_RESPONSE_BYTES`、`RedirectPolicy`、`ProtocolRetryPolicy`、`MultipartForm`、`MultipartPart`、`parse_retry_after`、`OutboundPacer`、`PacerConstraint`、`PacerPriority`、`PacerDecision`、`AimdConfig`、`TargetCircuitBreaker`、`CircuitBreakerConfig`、`CircuitState`、`CircuitPermit`<br>另有 `testing` feature 下的 `HttpFake`、`FakeResponse`、`RecordedRequest` |
| `kxed::plugins::i18n`<br>[多语言](../../crates/plugins/docs/I18N.md)<br>`i18n` | `I18nPlugin`、`I18nConfig`、`SiteI18nConfig`、`I18nCapability`、`AppCtxI18n`、`I18n`、`SiteI18n`、`DateLength`、`TextDirection`、`Catalog`、`CatalogBuilder`、`CatalogLookup`、`OverlayCatalog`、`Locale`、`LocaleInputs`、`LocaleCookie`、`LocaleNegotiation`、`NotificationLocale`、`PreferredLocale`、`RenderedNotification`、`RequestLanguage`、`RouteLocaleRule`、`LanguageSetup`、`Language`、`PageLanguage`、`MessageArg`、`NumberOptions`、`PluralKind`、`I18nError`、`I18nIntegrityReport`、`SyntaxIssue`、`LocaleKeyIssue`、`PlaceholderMismatch`、`MessageEntry`、`MessageSourceIssue`、`MessageSourceProblem`、`read_messages`、`write_messages`、`check_setup`、`check_catalog_integrity`、`check_message_sources`、`load_dir`、`negotiate`、`extract_path_locale`、`build_locale_prefix_redirect`、`cookie_locale`、`cookie_locale_named`、`locale_set_cookie`、`locale_set_cookie_named`、`validate_message_ftl`、`render_metrics`、`LOCALE_COOKIE`、`LOCALE_COOKIE_MAX_AGE`、`MAX_ACCEPT_LANGUAGE_BYTES`、`MAX_LOCALE_BYTES`<br>另有 `i18n-db` feature 下的 `DynamicTranslations`、`I18nDbConfig`、`I18nTables`、`TranslationStore`、`TranslationStoreFuture`、`SqlTranslationStore`、`TranslationEntry`、`TranslationUpdated`、`translations_migrations`、`translations_migrations_for`、`TRANSLATIONS_TABLE`、`TRANSLATIONS_TABLE_SUFFIX`<br>另有 `i18n-delivery` feature 下的 `publish_messages`、`restore_messages`、`MessageTarget`、`MessageRelease`、`MessageReleaseError`、`DEFAULT_MESSAGE_PACK_ID` |
| `kxed::plugins::identity`<br>[统一身份底座](../../crates/plugins/docs/IDENTITY.md)<br>`identity` | 子模块 `adapters`、`cli`、`compat`、`config`、`error`、`events`、`factors`、`hooks`、`metrics`、`middleware`、`model`、`normalize`、`plugin`、`public_id`、`routes`、`service`、`store`、`tenancy`、`types`（启用 SQL 特性下另有 `migrate`、`SqlIdentityStore`）<br>插件、配置与能力（`IdentityPlugin`、`IdentityCapability`、`IdentityBackend`、`IdentityBackendKind`、`IdentityConfig`、`IdentityPolicy`、`RuntimePolicyOverrides`、`RealmConfig`、`PasskeyRealmConfig`、`ScopeRule`、`IdentityRule`、`CredentialRules`、`PasswordPolicy`、`TotpRuleConfig`、`PasskeyRuleConfig`、`OtpRuleConfig`、`OAuthRuleConfig`、`ApiKeyPolicy`、`WithdrawalPinPolicy`、`SessionPolicy`、`SessionTransport`、`WebSessionConfig`、`AppSessionConfig`、`GuestSessionConfig`、`CookiePolicy`、`CookieSameSite`、`OverflowPolicy`、`ErasurePolicy`、`DeleteMode`、`ReRegistrationPolicy`、`apply_runtime_overrides`，`settings` 下另有 `sync_runtime_overrides_from_settings`）<br>核心服务、模型与事件（`IdentityService`、`IdentityHandle`、`IdentityRateLimiter`、`SessionReadCache`、`IdentityError`、`IdentityEvent`、`IdentityEventBus`、`PendingEvents`、`IdentityHooks`、`NoopIdentityHooks`、`SharedIdentityHooks`、`AuthActionKind`、`RiskCtx`、`RiskDecision`、`IdentityMetrics`、`IdentityMetricsSnapshot`、`UtcTimestamp`、`BlindIndexRing`、`AuditActorStamp`、`NormalizedIdentifier`、`mask_identifier`、`normalize_display_name`、`normalize_identifier`、`validate_iana_timezone`、`validate_locale_tag`、`PublicIdGenerator`、`PrefixedRandomGenerator`、`RandomDigitsGenerator`、`SequentialGenerator`、`User`、`UserView`、`UserKind`、`UserStatus`、`UserIdentity`、`UserIdentityView`、`IdentityType`、`IdentityStatus`、`UserCredential`、`UserCredentialView`、`CredentialType`、`CredentialStatus`、`ApiKeyMeta`、`PasskeyMeta`、`TotpMeta`、`UserSession`、`UserSessionView`、`SessionKind`、`SessionTicket`、`SessionWithUser`、`ChallengeTokenPayload`、`RequiredAction`、`AuthEventRecord`、`UserMergeRecord`、`UserPrivacySnapshot`、`TenantRecord`、`TenantStatus`、`MembershipRecord`、`MembershipStatus`、`TenantInvitationRecord`、`TenantInvitationStatus`、`IssuedTenantInvitation`、`TenancyService`、`TenancyStore`、`TenantSortBy`、`UserSortBy`、`PageResult`、`is_tenant_active`、`IdentityStore`、`SharedIdentityStore`、`MemoryIdentityStore`、`IdentityTables`、`BindIdentityRequest`、`DeleteAccountRequest`、`ImportUserRequest`、`IssueApiKeyRequest`、`IssueSessionOptions`、`IssuedApiKey`、`IssuedSession`、`LoginOutcome`、`PasswordLoginRequest`、`AutoPasswordLoginRequest`、`RebindIdentityRequest`、`RegisterRequest`、`RekeyReport`、`ReopenAccountRequest`、`TotpEnrollmentOutput`、`TxOutput`、`UserAccountSummary`、`VerifiedApiKey`、`BootstrapAdminOutput`、`IdentityCliOps`、`IdentityDryRunReport`）<br>标准路由、中间件与跨插件适配器（`IdentityRoutes`、`RouteSlot`、`IdentitySessionMiddleware`、`IdentitySessionMode`、`IdentitySessionService`、`IdentitySessionExtractor`、`AuthSession`、`CurrentIdentity`、`IdentityAuthValidator`、`CedarIdentitySubscriber`、`CedarPrincipalChange`，`auth-oauth-provider` 下有 `IdentityOidcSubjects`、`IdentityOAuthSubjectSource`，`auth-sync` 下有 `IdentityHubPatVerifier`，`rpc-mcp` 下有 `IdentityMcpAuthenticator`，`rpc-jsonrpc` 下有 `IdentityJsonRpcAuthenticator`，`livecell-fly` 下有 `FlyIdentityAdapter`、`IdentityApiTokenService`） |
| `kxed::plugins::ledger`<br>[账本](../../crates/ledger/docs/LEDGER.md)<br>`ledger` | 插件与服务（`LedgerPlugin`、`LedgerConfig`、`LedgerBackendKind`、`LedgerCapability`、`AppCtxLedger`、`LedgerService`、`LedgerRuntimeConfig`、`LedgerError`、`LedgerDomainEvent`、`LedgerBatchCommittedEvent`、`LedgerSnapshotSavedEvent`、`LedgerEventSink`、`NoopLedgerEventSink`、`GroupCommitter`、`LedgerPlacement`、`LedgerOwnership`、`LocalLedgerPlacement`、`InstalledLedgerPlacement`）<br>内核与局内账本（`LedgerEngine`、`LedgerEngineConfig`、`LedgerPolicy`、`AllowAllPolicy`、`Account`、`AccountFlags`、`Transfer`、`TransferFlags`、`TransferStatus`、`CreateAccountResult`、`CreateTransferResult`、`TrialBalance`、`CommittedBatch`、`CommittedTransfer`、`PendingState`、`StoredTransfer`、`TombstoneRecord`、`RefundDelta`、`ResolvedPending`、`SessionLedger`、`SeatBalance`、`SessionCheckpoint`、`SettlementEntry`、`SessionError`）<br>存储契约（`LedgerStore`、`StoreFuture`、`StoreError`、`MemoryLedgerStore`、`LocalWalStore`、`GroupState`、`GroupSnapshot`、`CommitReceipt`、`ColdTransferLookup`、`LedgerCommitEvent`）<br>另有 `ledger-sql` feature 下的 `SqlLedgerStore`、`LedgerTables`、`LedgerTablesError`、`ledger_migrations`、`ledger_migrations_with_tables` |
| `kxed::plugins::livecell`<br>[页面接入](../../crates/plugins/docs/LIVECELL.md)<br>`livecell` | 运行时与 Plugin（`LivecellPlugin`、`LivecellCapability`、`LivecellConfig`、`LivecellRuntime`、`LivecellLimits`、`LivecellMetricsSnapshot`、`LivecellAppCtx`、`AppCtxLivecell`、`Livecell`、`RecoveryConfig`、`ForwardConfig`、`LivecellSwitchMode`、`LivecellCookieConfig`、`CommandTransport`、`PushTransport`、`PushReplay`、`SseWriter`、`SseWriteError`、`sse_response`、`sse_response_with_heartbeat`、`hooks`、`runtime_metrics`、`idle_metrics`、`PROTOCOL_VERSION`、`CAPS_HEADER`、`with_region_patch_cap`、`not_found_page`）<br>组件（`LiveComponent`、`ComponentBox`、`ComponentCall`、`ComponentEvent`、`ComponentFuture`、`ComponentOperation`、`ComponentUpdate`、`UpdatePart`、`MountCtx`、`MountReason`、`MountError`、`MountedPage`、`EventCtx`、`QueryCtx`、`RenderCtx`、`RenderOperation`、`Effect`、`EffectDelivery`、`FieldErrors`、`StreamAt`、`StreamItem`、`StreamSpec`、`LiveStream`、`Dispatch`、`RemountReason`、`Remounted`、`LiveTest`、`ProcedureUsage`、`LiveProcedures`、`Procedures`、`OwnedProcedures`、`ProcedureInfo`、`ProcedureKind`、`ProcedureRunner`、`current_procedures`、`SubmitRejection`、`SubmitRejectionKind`、`SubmitRejectionHook`<br>另有 `testing` feature 下的 `LiveBrowser`）<br>页面与 HTML（`Document`、`DocumentError`、`Layout`、`StaticDocumentOptions`、`PageChrome`、`HeadTag`、`page_head_tags`、`Text`、`Slot`、`url`、`ConnectedPage`、`ConnectOutcome`、`PageAddressing`、`LocalAddressing`、`AddressError`、`PageCallError`、`ClientKind`、`ClientMessage`、`DecodedMessage`、`ServerMessage`、`NoticeCopy`）<br>资产（`Assets`、`AssetConfig`、`AssetSource`、`AssetDescriptor`、`AssetDescriptorSource`、`AssetDirError`、`AssetOverrideReport`、`AssetPublishReport`、`check_asset_directory`、`content_hash`、`Script`、`ScriptOrder`、`Style`、`script`、`style`、`ALPINE_VERSION`、`ASSET_VERSION`、`REQUIRED_CSP`、`RUNTIME_JS`、`STYLE_CSS`、`THEME_ATTRIBUTE`、`THEME_STORAGE_KEY`）<br>访问者与多语言（`Viewer`、`ViewerProfile`、`ViewerTenant`、`AuthorizeReason`、`NavigationAuthorizeRequest`、`NavigationAuthorizer`、`NavigationDecision`、`Catalog`、`CatalogBuilder`、`Locale`、`LocaleInputs`、`MessageArg`、`PageLanguage`、`Language`、`RequestLanguage`、`RequestViewer`、`I18nError`、`negotiate`、`LOCALE_COOKIE`）<br>topic 与多实例（`TopicMessage`、`LivecellForward`、`LivecellInbound`、`InboxFuture`、`mesh`、`store`、`MAX_TOPIC_MESSAGE_BYTES`）<br>上传（`UploadCtx`、`UploadHandler`、`UploadRequest`、`ImportRequest`、`UploadReservation`、`UploadCredentials`、`UploadLocality`、`UploadTokenKey`、`UploadedFile`、`current_upload_ctx`<br>另有 `livecell-object-store` feature 下的 `ObjectStoreUploads`、`ObjectStoreUploadConfig`）<br>通知（`NotificationRecord`、`NotificationRenderer`、`LiveNotice`）<br>错误（`LiveError`、`LiveErrorKind`、`LiveResult`、`LiveResultExt`、`RuntimeError`、`ProtocolError`、`CommandError`、`into_live_error`、`runtime_error_of`）<br>字段动作常量（`FIELD_ADD`、`FIELD_APPEND`、`FIELD_DATE`、`FIELD_DUPLICATE`、`FIELD_LOAD_MORE`、`FIELD_NEXT`、`FIELD_PREV`、`FIELD_REMOVE`、`FIELD_REORDER`、`FIELD_SELECT`、`FIELD_TOGGLE`）<br>子模块 `sdui`（`livecell-sdui` feature）与 `fly`（`livecell-fly` feature，整体再导出 `kxed-livecell`，另有 `FlyForm`、`FlyRecord`、`FlyResource` 派生宏与 `into_resource_error`），`livecell-fly` 下另有 `AccountHook`、`AccountIdentifier`、`AccountPageCtx`、`AccountPageKind`、`AccountPageOutcome`、`AsyncAccountHookRegistry`、`OverrideHookMode`、`LoginFieldConfig`、`PasswordHasher`、`PasswordParams`、`RecoveryCodeEntry`、`SecurityStamp`、`TotpEngine`、`TotpSealer`、`AuditLogPresenter`、`AuditLogExtraColumn`、`AuditExtraColumnKind`、`register_audit_log_presenter`、`register_submit_rejection_hook`、`FlyAccountCapability`、`FlyAccountPlugin`、`FlyIdentityService`、`FlyStatelessSpokePlugin`、`FlyConfig`、`FlyAccountConfig`、`FlyDevLoginConfig`、`RequireTotpPolicy`、`Tenancy`、`FlySsoConfig`、`FlySsoRevocationConfig`、`SsoRevocationMode`、`SsoUnavailablePolicy`、`StatelessSsoClaims`、`SsoRevocationCheck`、`SsoStrictOriginCheck`、`FlyAccounts`、`FlyActor`、`FlyAdmin`、`FlyRecordAudit`、`FlyTwoFactor`、`FlyAccountResourceError`、`USERNAME_TAKEN_CODE`（受保护账号拦截返回 `fly_account_protected_conflict`）、`CronAdmin`、`CronSchedulePageView`、`CronScheduleView`、`CronSchedulesResource`、`AppLauncherCard`、`AppLauncherConfig`、`app_launcher_router`、`render_app_launcher_html`、`SwitcherAppEntry`、`SwitcherAppsRequest`、`SwitcherAppsSnapshot`、`SwitcherPublishFailure`、`SwitcherPublishReport`、`is_loopback_url`、`is_public_https_url`、`is_safe_switcher_url`、`is_strict_production_app`、`filter_switcher_entries`、`apply_switcher_entries`；`livecell-fly` 与 `mesh` 同时开启时另有 `FlySwitcherHub`、`FlySwitcherSpoke`、`MESH_METHOD_SWITCHER_APPS`、`MESH_TOPIC_SWITCHER_UPDATED`<br>另在 `livecell-fly` 与 `notify` 同时开启时有 `NotifyAdmin`、`NotifyChannelView`、`NotifyChannelsResource`、`NotifyDeadLetterPageView`、`NotifyDeadLetterView`、`NotifyDeadLettersResource`、`StoreNotifyAdmin`、`DEFAULT_NOTIFY_OPS_ACTION`，`livecell-fly-seaorm` 下另有 `AccountTables`、`AccountTablesError`、`FlyDatabaseAccountPlugin`、`FlyPanels`、`SeaOrmAuditLog`、`TotpVault`、`FLY_APP_ACCESS_ACTION`、`FLY_PANEL_ACCESS_ACTION`、`fly_access_schema_fragment`<br>视图与响应式（`kxed_view` 重导出：`view`、`View`、`ViewAsset`、`AssetCollector`、`AttrBag`、`BinaryPatchFrame`、`BlockArena`、`BlockSnapshot`、`BoxView`、`CompiledView`、`ComponentCache`、`DepEpoch`、`DepStore`、`DepTracker`、`DynView`、`DynamicSlot`、`EvalMode`、`GlobalAttributes`、`HtmlBuffer`、`HtmlElement`、`HydrateManifest`、`JsonPatchFrame`、`KeyedItemSnapshot`、`KeyedPatchOp`、`Lazy`、`ListKey`、`Memo`、`PatchFlags`、`PatchOp`、`PreEscaped`、`ReactiveLimits`、`RenderSink`、`RenderSsr`、`RenderSsrExt`、`ScopedRuntime`、`Signal`、`SlotId`、`WireTemplateDef`、`WireTemplateId`、`batch`、`diff_blocks`、`diff_keyed_list`、`effect`、`escape_attr_into`、`escape_text_into`、`is_safe_attr_name`、`is_safe_url`、`memo`、`on_cleanup`、`signal`、`with_runtime`） |
| `kxed::plugins::mail`<br>[邮件收发](../../crates/plugins/docs/MAIL.md)<br>`mail` | `MailPlugin`、`MailConfig`、`MailAccountConfig`、`MailAuth`、`MailAuthMechanism`、`MailTlsMode`、`MailCapability`、`AppCtxMail`、`Mailer`、`MailAddress`、`MailMessage`、`MailAttachment`、`MailAttachmentData`、`MailReceipt`、`MailError`、`MailEvent`、`MailEventBus`、`MailSentEvent`、`MailSendFailedEvent`、`MailFake`、`RecordedMail`、`RecordedAttachment`、`DEFAULT_EVENT_CHANNEL_CAPACITY`、`DEFAULT_MAX_ATTACHMENT_BYTES`、`DEFAULT_MAX_RECIPIENTS`、`MAX_ATTACHMENT_BYTES_LIMIT`、`MAX_RECIPIENTS_LIMIT`，另有 `mail-imap` / `mail-pop3` feature 下的共享入站与传输模块 `inbound`、`tls`、`InboundMail`、`InboundAttachment`、`InboundInlineAsset`、`InboundMailLimits`、`DEFAULT_MAX_INBOUND_MESSAGE_BYTES`、`DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES`、`DEFAULT_MAX_INBOUND_ATTACHMENTS` 以及子模块 `imap`（`mail-imap`）与 `pop3`（`mail-pop3`） |
| `kxed::plugins::mesh`<br>[跨应用调用](../../crates/plugins/docs/MESH.md)<br>`mesh` | `MeshPlugin`、`MeshCapability`、`MeshBoundAddr`、`AppCtxMesh`、`MeshClient`、`MeshPeerClient`、`MeshStream`、`MeshStreamSender`、`MeshStreamReceiver`、`MeshConfig`、`MeshPeerConfig`、`MeshTlsConfig`、`MeshDialMode`、`MeshE2eMode`、`MeshCaller`、`MeshDirection`、`MeshPeerInfo`、`MeshInstanceInfo`、`MeshBroadcastReport`、`MeshBroadcastFailure`、`MeshError`、`MESH_SUBPROTOCOL`、`MESH_PROTOCOL_VERSION`、`CAP_E2E_SUPPORTED`、`CAP_E2E_REQUIRED`、`DEFAULT_MESH_PATH`、`DEFAULT_MAX_FRAME_BYTES`、`DEFAULT_MAX_IN_FLIGHT`、`DEFAULT_MAX_CONNECTIONS`、`DEFAULT_STREAM_INITIAL_CREDITS`、`DEFAULT_COMPRESSION_THRESHOLD_BYTES`、`DEFAULT_PEER_CONNECTIONS`、`MAX_INSTANCE_ID_BYTES`、`MAX_PEER_CONNECTIONS`、`MAX_PEER_TOTAL_CONNECTIONS`、`DEFAULT_DNS_REFRESH_INTERVAL_SECS`、`DEFAULT_BROADCAST_CONCURRENCY`、`MIN_FRAME_BYTES`、`MIN_PSK_BYTES` |
| `kxed::plugins::notify`<br>[多通道通知](../../crates/plugins/docs/NOTIFY.md)<br>`notify` | `NotifyPlugin`、`NotifyConfig`、`NotifyCapability`、`AppCtxNotify`、`Notify`、`NotifyMany`、`Notification`、`DatabaseNotification`、`Notifications`、`Recipient`、`Channels`、`ChannelStatus`、`NotifyChannel`、`ChannelDelivery`、`ChannelOutcome`、`HttpChannel`（另开 `http-client`）、`SmsProvider`、`SmsSendFuture`、`SmsChannel`、`SmsMessage`、`SmsOutcome`、`SmsReceipt`、`SmsError`、`SmsRouter`、`SmsAttemptTrace`、`SmsDispatchResult`、`SmsCapabilities`、`SmsDeliveryStatus`、`SmsReportOutcome`、`SmsDeliveryReport`、`SmsDeliveryReceipt`、`SmsReportFuture`、`SmsReceiptResolver`、`SmtpChannel`、`SmtpChannelAttachment`、`SmtpChannelMessage`（另开 `mail`）、`Sent`、`NotifyStore`、`NotifyStoreBackend`、`NotifyStoreFuture`、`NotifyTables`、`SqlNotifyStore`、`NewNotification`、`OutboxDelivery`、`NotifyRelay`、`RelayReport`、`DeadLetter`、`DeadLetterReplay`、`NotifyError`、`NotifyEvent`、`NotifyEventHook`、`NotifyEventOutcome`、`NotifyEventSink`<br>表名与上限（`NOTIFICATIONS_TABLE`、`OUTBOX_TABLE`、`DEAD_LETTER_TABLE`、`MAX_BATCH_SIZE`、`MAX_BODY_BYTES`、`MAX_COUNTED_PENDING_ROWS`、`MAX_NAME_BYTES`、`MAX_PURGE_IDS`、`MAX_RECIPIENT_ID_BYTES`、`MAX_RECIPIENT_KIND_BYTES`、`MAX_REPLAY_ROWS`）<br>另有 `notify-webpush` feature 下的 `WebPushChannel`、`WebPushConfig`、`WebPushCredentialFuture`、`WebPushCredentialResolver`、`WebPushSubscription`、`WebPushMessage`、`WebPushNotification`、`WebPushNotificationAction`、`DeclarativeWebPushNotification`、`WebPushUrgency`、`WebPushError`、`encrypt_web_push_payload`、`sign_vapid_jwt`、`DECLARATIVE_WEBPUSH_CONTENT_TYPE`、`DECLARATIVE_WEBPUSH_VERSION`、`DEFAULT_VAPID_EXPIRATION`、`DEFAULT_WEBPUSH_CONTENT_TYPE`、`DEFAULT_WEBPUSH_TTL`、`MAX_VAPID_EXPIRATION`、`MAX_WEBPUSH_PAYLOAD_BYTES`<br>另有 `notify-fcm` feature 下的 `FcmChannel`、`FcmConfig`、`FcmCredentialFuture`、`FcmCredentialResolver`、`FcmMessage`、`FcmTarget`、`FcmError`、`DEFAULT_FCM_ENDPOINT_BASE`、`DEFAULT_FCM_TOKEN_URI` |
| `kxed::plugins::nsh`<br>[原生容器](../../crates/plugins/docs/NSH.md)<br>`nsh` | `NshPlugin`、`NshConfig`、`NshWebConfig`、`NshCapability`、`NshHandle`、`AppCtxNsh`、`NshError`、`NshEvent`、`NshEventEmitter`、`NshEventKind`、`NshEventListener`、`NshTablesError`、`NshSigningKey`、`NshPlatform`、`NshPackageRecord`、`NewNshPackage`、`NshAppRelease`、`NewNshAppRelease`、`NshPlatformAsset`、`NshPatchAsset`、`NshRevocationList`、`NshManifest`、`NshManifestPackage`、`NshManifestNotesEntry`、`NshSignedManifest`、`NshStore`、`NshStoreFuture`、`MemoryNshStore`、`NshTables`、`sha256_hex`、`validate_app_id`、`validate_asset_file_name`、`validate_channel`、`verify_ed25519_signature`、`DEFAULT_NSH_PREFIX`、`DEFAULT_NSH_CHANNEL`、`DEFAULT_NSH_PACKAGES_TABLE`、`DEFAULT_NSH_APP_RELEASES_TABLE`、`DEFAULT_NSH_REVOCATIONS_TABLE`、`DEFAULT_NSH_BLOBS_TABLE`<br>另有 `nsh-sql` 下的 `SqlNshStore`、`nsh_migrations`、`nsh_migrations_with_tables`，以及 `nsh-ssr` 下的 `NshSsr`、`NshPage` 和 `NshPlugin::with_ssr` |
| `kxed::plugins::object_store`<br>[对象存储](../../crates/plugins/docs/OBJECT-STORE.md)<br>`object-store` | `ObjectStorePlugin`、`S3Config`<br>本机目录后端的 `LocalStoreConfig`<br>两种后端共用的 `ObjectStoreConfig`、`ObjectStoreMirrorPolicy`、`ObjectStoreCapability`、`AppCtxObjectStore`、`ObjectStoreClient`、`VersionedDeleter`、`ObjectPath`、`ObjectPage`、`MAX_LIST_PAGE`、`ObjectReader`、`ObjectWriter`、`SignedUrlOptions`、`VariantSpec`、`VariantFit`、`S3ClientPool`、`MediaKind`、`MediaProbe`、`sniff_media`、`probe_image_dimensions`、`classify_media_kind`、`redact_path_summary`、`ObjectStoreError`、`ObjectStoreEvent`、`ObjectStoreEventBus`、`ObjectStoreOperation`、`DEFAULT_EVENT_CHANNEL_CAPACITY`<br>上游 crate `object_store`、`FilePartStore`、`StoredFile`<br>另有 `object-store-tus` feature 下的 `TusConfig`、`TusService`、`TusHooks`、`TusCreateRequest`、`TusCompletedUpload`、`TusError`、`TusSession`、`TusSessionLock`、`TusSessionStore`、`CacheTusSessionStore`、`TusSweepReport`、`TUS_VERSION`、`MIN_PART_SIZE_BYTES`、`DEFAULT_PART_SIZE_BYTES`、`DEFAULT_MAX_PATCH_BYTES`、`DEFAULT_MAX_SIZE_BYTES`、`DEFAULT_SESSION_LIFETIME`、`DEFAULT_LOCK_LEASE`、`DEFAULT_LOCK_WAIT`、`DEFAULT_STAGING_PREFIX` |
| `kxed::plugins::inspect`<br>[运行时诊断](../../crates/plugins/docs/INSPECT.md)<br>`inspect` | `InspectPlugin`、`InspectConfig`、`InspectedRequests`、`InspectedRequest`、`InspectedStatement`、`InspectedLog`、`InspectedPanels`、`InspectedPanelTrace`、`InspectedPanelPayload`、`layer`、`MAX_ENTRIES` |
| `kxed::plugins::debug_bar`<br>[调试面板](../../crates/plugins/docs/DEBUG-BAR.md)<br>`debug-bar` | `DebugBarPlugin`、`DebugBarConfig`、`DebugBarActivation`、`DebugAccessCheck`、`DebugStore`、`DebugTraceRecord`、`DebugTraceSummary`、`DebugPanelPayload`、`layer`、`DEBUG_ACTION`、`DEBUG_COOKIE`、`DEBUG_HEADER`、`MAX_TRACES` |
| `kxed::plugins::openapi`<br>[接口文档](../../crates/plugins/docs/OPENAPI.md)<br>`openapi` | `OpenApiPlugin`、`OpenApiConfig`、`RouteDocs`、`methods`、`Routes`、宏 `routes!`、上游 crate `utoipa` |
| `kxed::plugins::outbox`<br>[事务发件箱](../../crates/plugins/docs/OUTBOX.md)<br>`outbox` | 统一 Outbox 调度底座：`BackoffSchedule`、`JitterMode`、`LeaseOwner`、`OutboxRelayPolicy`、`ManagedRoundOutcome`、`StopBudget`、`StopGate`、`run_relay_loop`、`run_relay_loop_with_drain`、`run_managed_relay_loop`、`surrender_with_deadline`、`wakeup_channel_name`、`DeliveryDisposition`、`format_uncertain_reason`、`ManagedWorkerConfig`、`run_managed_worker_loop`，另开 `redis` 时导出 `RedisWakeupBus`、`RedisWakeupSubscriber`，另开 `outbox-sql` 时导出 `DueScanWindow` |
| `kxed::plugins::reliable_push`<br>[可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md)<br>`reliable-push` | `ReliablePushPlugin`、`ReliablePushConfig`、`ReliablePushBackendKind`、`ReliablePushTables`、`ReliablePushTablesError`、`DEFAULT_EVENTS_TABLE`、`DEFAULT_TOPICS_TABLE`。启用 `reliable-push-sql` 后增加 `SqlPush`、`reliable_push_migrations`、`reliable_push_migrations_with_tables` |
| `kxed::plugins::redis`<br>[Redis 连接](../../crates/plugins/docs/REDIS.md)<br>`redis` | `RedisPlugin`、`RedisConfig`、`RedisCapability`、`RedisPool`、`AppCtxRedis`、`RedisError`、`redis_error_of`、Cluster 槽位与批量辅助（`cluster`、`HASH_SLOT_COUNT`、`escape_hash_tag`、`strip_or_escape_prefix`、`hash_tag`、`tagged_key`、`key_slot`、`key_slot_bytes`、`is_same_slot`、`group_keys_by_slot`、`mget_values`、`del_keys`）、全副本跨进程广播通道（`broadcast`、`broadcast_channel_name`、`AppCtxBroadcast`、`BroadcastBus`、`BroadcastChannelName`、`BroadcastError`、`BroadcastEvent`、`BroadcastSubscribeOptions`、`BroadcastSubscription`、`RawBroadcastSubscription`、`DEFAULT_BROADCAST_CAPACITY`）、分布式槽位租约池（`SlotLeasePool`、`SlotLeaseOptions`、`SlotLease`、`SlotLeaseReleaseReason`、`SlotPoolHeartbeat`、`SlotLeaseError`、`SlotLeaseStore`、`SlotLeaseFuture`、`MemorySlotLeaseStore`、`RedisSlotLeaseStore`）<br>上游 crate `fred`<br>另有 `redis-replicas` feature 下的 `RedisReplicaConfig` |
| `kxed::plugins::rollups`<br>[增量汇总](../../crates/plugins/docs/ROLLUPS.md)<br>`rollups` | 插件与核心（`RollupsPlugin`、`RollupsConfig`、`RollupsGuardMode`、`RollupsCapability`、`AppCtxRollups`、`Rollups`、`RollupEngine`、`RollupError`、`UnmarkedSourceWriteError`、`ReportCutoff`）<br>契约与时钟（`RollupKey`、`RollupSlice`、`RollupMeasures`、`RollupRow`、`RollupSpec`、`RollupSource`、`RollupSourceSpec`、`WatchedTableRule`、`RollupClock`、`SharedRollupClock`、`SystemRollupClock`、`UtcDay`、`RollupDayValue`）<br>存储与快照护栏（`RollupLedgerStore`、`RollupStore`、`RollupTables`、`WindowRow`、`MarkRow`、`DoneDays`、`RollupWriteLock`、`WriteLockGuard`、`SnapshotBackend`、`SnapshotSession`、`SnapshotCtx`、`SnapshotUsage`、`SnapshotUsageCollector`、`NoopSnapshotUsageCollector`、`WriteGuard`、`GuardedConnection`、`GuardedTransaction`）<br>报告与事实流（`TickReport`、`WorkReport`、`RollupWorkKind`、`CheckReport`、`RollupsStatusSnapshot`、`RollupStatusEntry`、`FactFeed`、`SourceFacts`、`FactSourceSpec`、`FactPageOptions`、`FactPage`、`FactRecord`、`FactCountEntry`、`SinceCursor`）<br>函数（`add_duration`、`build_insert_statement`、`compute_cell_diff`、`cutoff_not_published_response`、`datetime_to_micros`、`elapsed_secs`、`floor_tick`、`format_sql_timestamp`、`into_fact_http_response`、`is_untracked`、`is_within_migration`、`load_existing_rows`、`micros_to_datetime`、`mysql_physical_clock_sql`、`next_tick_after`、`postgres_physical_clock_sql`、`refresh_rollup`、`refresh_rollup_day`、`refresh_rollup_slices`、`require_published_cutoff`、`sub_duration`、`tidb_as_of_sql`、`tidb_physical_clock_sql`、`tidb_session_snapshot_sql`、`transaction_options_for`、`untracked`、`upsert_typed_rows_within`、`validate_table_prefix`、`within_marked_tx`、`within_migration`）与常量（`APP_WINDOW_KEY`、`DEFAULT_FACT_PAGE_LIMIT`、`DEFAULT_MAX_RECOMPUTE_BYTES`、`DEFAULT_MAX_ROWS_PER_TX`、`DEFAULT_SLICES_PER_CALL`、`DEFAULT_SLICE_CHUNK_SIZE`、`DEFAULT_TABLE_PREFIX`、`FACT_RETRY_AFTER_SECS`、`MARKS_TABLE_SUFFIX`、`MAX_FACT_PAGE_LIMIT`、`MAX_TABLE_PREFIX_BYTES`、`METRIC_DRIFT_TOTAL`、`METRIC_LAG_SECONDS`、`METRIC_ROUND_DURATION_SECONDS`、`METRIC_WRITTEN_ROWS_TOTAL`、`WINDOWS_TABLE_SUFFIX`） |
| `kxed::plugins::rpc`<br>[协议适配](../../crates/plugins/docs/RPC.md)<br>`rpc-grpc`、`rpc-jsonrpc`、`rpc-mcp`、`rpc-ts`、`rpc-java`、`rpc-php` 或 `vite` | 子模块 `grpc`（`GrpcProceduresPlugin`、`GrpcEvent`、`GrpcEventHook`、`GrpcEventOutcome`）<br>`jsonrpc`（`JsonRpcPlugin`、`JsonRpcRouter`、`JsonRpcRequest`、`JsonRpcResponse`、`JsonRpcId`、`JsonRpcError`、`JsonRpcEvent`、`JsonRpcEventHook`、`JsonRpcEventOutcome`、`JsonRpcCaller`、`JsonRpcAuthFailure`、`JsonRpcAuthenticator`、`JsonRpcCallCtx`、`JsonRpcDispatchResult`、`JsonRpcDispatcher`、`JsonRpcFuture`、`JsonRpcStrictSingleOptions`、`JsonRpcProtocolErrorKind`、`JsonRpcProtocolErrorCtx`、`JsonRpcProtocolErrorFormatter`、`APP_ERROR_MAX`、`APP_ERROR_MIN`、`DEFAULT_MAX_BATCH_SIZE`、`DEFAULT_MAX_BODY_BYTES`、`DEFAULT_PATH`、`DEFAULT_STRICT_MAX_ID_BYTES`、`INTERNAL_ERROR`、`INVALID_PARAMS`、`INVALID_REQUEST`、`JSONRPC_VERSION`、`METHOD_NOT_FOUND`、`PARSE_ERROR`，另开 `http-client` 时有 `JsonRpcClient`、`JsonRpcClientError`、`JsonRpcStrictResponseOptions`、`JsonRpcBatchItem`、`JsonRpcBatchOutcome`）<br>`mcp`（`McpPlugin`、`McpAuditOutcome`、`McpEvent`、`McpEventHook`、`McpGovernanceConfig`、`ProcedureGovernance`、`ProcedureRisk`、`RestrictedMcpConfig`、`RestrictedMcpAuthenticator`、`RestrictedMcpRequest`、`RestrictedMcpIdentity`、`RestrictedMcpAuthError`、`DEFAULT_MAX_EXECUTE_CALLS`、`DEFAULT_MAX_SEARCH_LIMIT`、`DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES`、`DEFAULT_RESTRICTED_TIMEOUT`、`DEFAULT_SEARCH_LIMIT`、`EXECUTE_TOOLS_NAME`、`SEARCH_TOOLS_NAME`）<br>`codegen`（离线命令与代码生成。启用对应特性后将命令编入应用。子模块 `java` 含 `generate`、`php` 含 `generate`、`ts` 含 `RpcTarget`、`RpcInt64Mode`、`RpcTsOptions`、`generate`、`generate_with`、`ERRORS`、`RUNTIME`、`WS`、`vite` 含 `PLUGIN_SOURCE`、`PLUGIN_REV`、`plugin_source`、`plugin_rev`、`write_or_check_plugin`） |
| `kxed::plugins::search`<br>[检索与索引](../../crates/plugins/docs/SEARCH.md)<br>`search` | Plugin 与句柄（`SearchPlugin`、`SearchConfig`、`AnalyticsConfig`、`SearchCapability`、`AppCtxSearch`、`Search`、`ConfiguredSearchEngine`、`SearchLimits`、`SearchError`）<br>检索（`Searchable`、`SearchRequest`、`SearchHits`、`SearchPage`、`Scope`、`Filter`、`FilterValue`、`Sort`、`SortOrder`、`Total`、`Hydrated`、`hydrate`、`scope_condition`）<br>索引（`IndexSchema`、`IndexWriter`、`IndexOperation`、`OperationOutcome`、`FieldType`、`SearchSyncStore`、`SearchSyncTables`、`SqlSearchSyncStore`、`sync`）<br>引擎（`Engine`、`EngineCapabilities`、`SearchEngineKind`、`SearchEngine`、`DatabaseEngine`、`MemoryEngine`，各引擎 feature 下的 `ElasticsearchEngine`、`ElasticsearchOptions`、`OpenSearchEngine`、`OpenSearchOptions`、`ClusterAuth`、`ClusterConfig`、`Refresh`、`RefreshSetting`、`MeilisearchConfig`、`MeilisearchEngine`、`TypesenseConfig`、`TypesenseEngine`）<br>上限（`DEFAULT_LIMIT`、`DEFAULT_TEXT_SEARCH_CONFIG`、`MAX_IN_VALUES`、`MAX_LIMIT`、`MAX_TEXT_BYTES`、`MAX_WINDOW`） |
| `kxed::plugins::security`<br>[请求安全](../../crates/plugins/docs/SECURITY.md)<br>`security` | `SecurityPlugin`、`SecurityConfig`、`SecurityCapability`、`SecurityMetrics`、`SecurityRejectReason`、`SecurityHeadersConfig`、`CspPreset`、`CorsConfig`、`CorsExemptPaths`、`CsrfConfig`、`CsrfExemptPaths`、`WsOriginExemptPaths`、`HttpsRedirectConfig`、`TrustedProxyConfig`、`TrustedProxyPolicy`，限流（`RateLimitConfig`、`RouteRateLimitConfig`、`RateLimitBackendKind`、`RateLimitFailurePolicy`、`AppCtxRateLimiter`、`RateLimiter`、`RateQuota`、`RateBudget`、`RateStatus`、`RateLimitError`、`RateQuotaError`） |
| `kxed::plugins::session`<br>[会话](../../crates/plugins/docs/SESSION.md)<br>`session` | Plugin 与配置（`SessionPlugin`、`SessionConfig`、`SessionCookieConfig`、`SessionMemoryConfig`、`SessionAnonymousConfig`、`SameSiteConfig`、`CookieProtection`、`SessionBackend`、`SessionBackendKind`、`SessionCapability`、`SessionMetrics`、`SessionBackendOperation`、`AppCtxSession`）<br>会话锁（`session_block`、`SessionBlock`、`SessionBlockService`）<br>extractor 与记录（`Session`、`SessionError`、`FlashedInput`、`SessionExpiry`、`Expiry`、`SessionClass`、`SessionKey`、`ParseSessionKeyError`、`SessionRecords`、`LoadedRecord`、`StoredRecord`）<br>存储（`SessionStore`、`SessionReader`、`SessionStoreLocality`、`SessionStoreScope`、`MemorySessionStore`，`session-redis` 下的 `RedisSessionStore`。`SessionTables` 随基础插件导出，启用 `session-sql` 或 SeaORM 驱动后另有 `SqlSessionStore`，配 `seaorm-migration` 另有 `session_migrations`、`session_migrations_with_tables`）<br>认证与 CSRF（`mark_authenticated`、`clear_authenticated`、`is_authenticated`、`cycle_id_keep_old`、`persist_until`、`csrf_token`、`verify_csrf`、`CsrfToken`、`CsrfError`、`RequireCsrfHeader`、`AUTHENTICATED_KEY`、`CSRF_HEADER`、`CSRF_SESSION_KEY`、`PERSIST_UNTIL_KEY`）<br>单账号设备排他租约（`session-lease` 下的 `lease`、`AppCtxDeviceLease`、`DeviceLease`、`DeviceLeaseCapability`、`DeviceLeaseError`、`DeviceLeasePlugin`、`Lease`）<br>上游 crate `tower_sessions_core` |
| `kxed::plugins::settings`<br>[动态设置](../../crates/plugins/docs/SETTINGS.md)<br>`settings` | `SettingsPlugin`、`SettingsCapability`、`SettingsConfig`、`SettingsGroup`（trait 与 derive）、`AppCtxSettings`、`SettingsError`、`SettingsStore`、`SettingsStoreFuture`、`SettingsRow`、`SqlSettingsStore`、`SettingsTables`、`SettingsTablesError`、`SettingChangedEvent`、`FeatureFlagChangedEvent`、`FeatureFlagChangeAction`、`SettingsChangeEvent`、`SettingsEventBus`、`DEFAULT_EVENT_CHANNEL_CAPACITY`<br>子模块 `groups` 与 `flags`<br>设置页字段 `SettingsField`、`SettingsFieldKind`，再开 `livecell-fly` 时的 Fly 设置页 `SettingsPage`，表名 `SETTINGS_TABLE`、`DEFAULT_SETTINGS_TABLE`、`DEFAULT_FEATURES_TABLE`、`DEFAULT_FEATURES_WRITE_LOCK_TABLE`，上限 `MAX_SETTINGS_BYTES`<br>功能开关与灰度放量（`AppCtxFeatures`、`Features`、`FeatureFlagStore`、`FeatureStoreFuture`、`FeatureOverrideRow`、`SqlFeatureFlagStore`、`FeatureMeta`、`FeatureScopeConfig`、`FeatureScopeLoader`、`ScopeOption`、`ScopeOptionsFuture`、`FeatureRollout`、`FeatureSnapshot`、`FeatureSummary`、`FeatureScopeOverride`、`FeaturesError`、`RequireFeature`、`RequireFeatureService`、`require_feature`、`FeaturesPage`、`FEATURES_TABLE`、`MAX_FEATURE_NAME_BYTES`、`MAX_SCOPE_BYTES`、`MAX_OVERRIDES`） |
| `kxed::plugins::spreadsheet`<br>[表格导入导出](../../crates/plugins/docs/SPREADSHEET.md)<br>`spreadsheet` | 插件与编解码（`SpreadsheetPlugin`、`SpreadsheetConfig`、`SpreadsheetCapability`、`AppCtxSpreadsheet`、`SpreadsheetError`、`spreadsheet_error_of`、`TabularFormat`、`TabularSchema`、`TabularSheet`、`ColumnSpec`、`ColumnFormat`、`CellValue`、`TabularReader`、`TabularWriter`、`TabularReadOptions`、`TabularWriteOptions`、`CsvReader`、`CsvWriter`、`CsvOptions`、`TemplateOptions`）<br>导入导出（`ImportMode`、`ImportOptions`、`ImportReport`、`ImportRowError`、`ImportedRow`、`RawRow`、`MappedRow`、`RowMapper`、`FieldIssue`、`HeaderResolution`、`ReceiptColumns`、`BatchApplyOutcome`、`StreamingExport`、`MultiSheetExport`、`ExportOptions`、`ExportSheet`、`CursorPage`、`ExportAuditEvent`、`TransferDispatchMode`、`AsyncExportOutcome`、`AsyncExportRequest`、`AsyncImportOutcome`、`AsyncImportRequest`、`SpreadsheetJobProgress`、`classify_transfer_size`、`normalize_header_token`、`run_import`）<br>上限常量（`DEFAULT_BATCH_SIZE`、`DEFAULT_DOWNLOAD_URL_LIFETIME`、`DEFAULT_EXPORT_PAGE_SIZE`、`DEFAULT_MAX_COLUMNS`、`DEFAULT_MAX_COMPRESSION_RATIO`、`DEFAULT_MAX_DECOMPRESSED_BYTES`、`DEFAULT_MAX_EXPORT_ROWS`、`DEFAULT_MAX_IMPORT_ROWS`、`DEFAULT_MAX_SYNC_BYTES`、`DEFAULT_MAX_SYNC_ROWS`），`object-store` 下有 `AsyncSpreadsheetRunner`，`spreadsheet-xlsx` 下有 `inspect_zip_bytes`、`XlsxOptions`、`XlsxReader`、`XlsxWriter`、`ZipInspection`（再开 `livecell-fly` 有 `fly_transfer_formats`、`XlsxExportFormat`、`XlsxImportFormat`），`notify` 下有 `notify_job_completed`、`SpreadsheetJobNotification`，启用 SeaORM 驱动后有 `SeaOrmFindFuture`、`SeaOrmImportCtx`、`SeaOrmImportStrategy`、`SeaOrmImporter`、`SeaOrmRowBinder` |
| `kxed::plugins::state_machine`<br>[状态机](../../crates/plugins/docs/STATE-MACHINE.md)<br>`state-machine` | Plugin 与配置（`StateMachinePlugin`、`StateMachineConfig`、`StateMachineBackendKind`、`StateMachineCapability`、`AppCtxStateMachine`、`StateMachineHandle`、`BoundMachine`、`TypedRecord`、`StateMachineError`、`StateMachineEventEmitter`、`StateMachineEventKind`、`StateMachineEventListener`、`StateMachineTransitionEvent`、`redact_identifier`）<br>声明式定义（`MachineDefinition`、`MachineBuilder`、`StateKey`、`EventKey`、`TransitionRule`、`GuardCtx`、`TransitionGuard`、`AfterTransitionEvent`、`AfterTransitionHook`、`BoxFuture`、`FireOptions`、`TransitionOutcome`）<br>存储适配器（`StateMachineStore`、`StoreFuture`、`StoreError`、`MachineRecord`、`TransitionRecord`、`CreateResult`、`CommitRequest`、`CommitResult`、`HistoryQuery`、`MemoryStateMachineStore`，`state-machine-redis` 下的 `RedisStateMachineStore`。`StateMachineTables` 随基础插件导出，启用 `state-machine-sql` 或 SeaORM 驱动后另有 `SqlStateMachineStore` 与 `PendingTxTransition`，配 `seaorm-migration` 另有 `state_machine_migrations`、`state_machine_migrations_with_tables`）<br>多步骤流程（`Flow`、`FlowDefinition`、`FlowBuilder`、`ChildSteps`、`FlowData`、`FlowSnapshot`、`FlowError`、`RunStatus`、`StepStatus`、`StepEffect`、`StepRecord`、`Lease`、`StepCtx`、`StepDone`、`StepFailure`） |
| `kxed::plugins::templates`<br>[模板渲染](../../crates/plugins/docs/TEMPLATES.md)<br>`templates` | `TemplatesPlugin`、`TemplatesConfig`、`SiteTemplatesConfig`、`TemplatesCapability`、`AppCtxTemplates`、`Templates`、`Rendered`、`EmbeddedTemplates`、`TemplateFormErrors`、上游 crate `minijinja` |
| `kxed::plugins::site_mount`<br>[站点挂载](../../crates/plugins/docs/SITE-MOUNT.md)<br>`site-mount` | `SiteMountPlugin`、`SiteMountConfig`、`SiteMountCapability`、`AppCtxSiteMount`、`SiteMountRegistry`、`SiteMountArtifact`、`SiteMountHtmlHook`、`SiteMountHtmlRequest`、`SiteMountError` |
| `kxed::plugins::web_ssr`<br>[服务端渲染](../../crates/plugins/docs/WEB-SSR.md)<br>`web-ssr` | `WebSsrPlugin`、`WebSsrConfig`、`WebSsrCapability`、`WebSsrError`、`SsrRenderer`、`SsrRenderConfig`、`SsrTemplate`、`KxedSsrRequest`、`KxedSsrResult`、`KxedSsrContext`、`KxedSsrHydrateContext`、`KxedSsrServerOnly`、`KxedSsrViewer`、`SsrCookiePolicy`、`SsrSetCookie`、`SsrContributor`、`SsrContributeCtx`、`SsrContribution`、`SsrDocumentHook`、`SsrDocumentHookCtx`、`SsrDocumentHookSlot`、`SsrHookOutput`、`VerifiedBuild`、`SmokeCheckReport`、`SmokeOptions`、`append_set_cookies`、`apply_cache_and_vary_headers`、`apply_cache_and_vary_headers_with_default`、`default_pool_size`、`escape_html`、`escape_json_str`、`escape_script_json`、`push_response_cookie`、`scan_ssr_bundle_blacklisted_imports`、`sha256_hex`、`smoke_check_ssr_bundle`、`validate_origin`、`verify_dist_artifacts`、`verify_ssr_bundle_file`、`DEFAULT_BUDGET_MS`、`DEFAULT_CONCURRENCY`、`DEFAULT_DEBUG_STACK_LIMIT_BYTES`、`DEFAULT_MAX_SSR_CALLS`、`DEFAULT_MEMORY_LIMIT_BYTES`、`DEFAULT_STACK_LIMIT_BYTES`、`DEFAULT_RENDER_BUDGET`、`DEFAULT_RENDER_CONCURRENCY`、`DEFAULT_RENDER_MEMORY_LIMIT` |
| `kxed::plugins::seaorm`<br>[数据库](../../crates/plugins/docs/SEAORM.md)<br>启用 SeaORM 驱动 | Plugin 与连接（`SeaOrmPlugin`、`DatabaseConfig`、`DatabaseCapability`、`DatabaseConnection`、`DatabaseConnectionName`、`NamedConnection`、`NamedConnections`、`AppCtxDatabase`、`AsConnection`、`SqlDialect`、`SqliteJournalMode`、`SlowStatementLevel`、`AutoMigrateMode`、`TiDbSessionPresetConfig`、`TiDbSessionPresetFailurePolicy`、`ErrorCause`、`DATABASE_CONNECTION_MISSING`、`dialect`、`bound_release`、`close_budget`、`fence`、`ddl_lock_key`、`lock_for_ddl`、`lock_for_ddl_named`、`schema_current`、`begin_transaction`、`begin_transaction_with_options`、`transaction`、`transaction_for`、`CancellableTransaction`、`TransactionTimeoutOptions`、`TimeoutPhase`、`RollbackConfirmation`、`RollbackHandle`、`TimedTransactionError`、`DEFAULT_TRANSACTION_CLEANUP_TIMEOUT`、`MYSQL_TIDB_SESSION_STATEMENTS`、`SessionDialect`、`SessionPreflightReport`、`SessionProbeResult`、`SessionStatement`、`preflight_session_statements`、`preflight_session_statements_with`、`session_statements_for`<br>上游 crate `sea_orm`）<br>路由模型绑定与加密列（`Found`、`FoundOf`、`FoundWithTrashed`、`FoundWithTrashedOf`、`RouteBinding`、`Encrypted`、`Translatable`）<br>分页与列表 procedure（`PaginateJson`、`ListSpec`、`FilterColumnSpec`、`FilterSpecKind`、`SortColumns`、`AppCtxList`）<br>子模块 `audit`、`batch`（分批写入、分片查询、限速批量清理与慢批熔断：`insert_many_chunked`、`query_in_chunks`、`prune_in_batches`、`PruneOptions`、`PruneReport`、`BackfillGuard`、`SharedBackfillGuard`、`BackfillGuardConfig`、`BackfillGuardDecision`、`BackfillGuardMetrics`、`DEFAULT_INSERT_CHUNK_SIZE`、`DEFAULT_QUERY_IN_CHUNK_SIZE`、`DEFAULT_PRUNE_BATCH_SIZE`、`DEFAULT_PRUNE_PAUSE`、`DEFAULT_MAX_SINGLE_BATCH_DURATION`、`DEFAULT_SLOW_BATCH_DURATION`、`DEFAULT_SLOW_BATCH_WINDOW`、`DEFAULT_SLOW_BATCH_THRESHOLD`、`DEFAULT_SOFT_BACKOFF`）、`tenant`、`lock_version`、`tidb`（TiDB Cloud / TiFlash 原生建表、副本与安全 DDL 守卫原语：`TiDbTableOptions`、`TiDbTtl`、`RangePartition`、`RangeBound`、`TiDbMigrationTarget`、`TiFlashOutcome`、`ColumnCommentExt`、`render_create_table`、`render_create_index`、`create_table_with_options`、`ensure_tiflash_replica`、`index_exists`、`drop_index_if_exists`、`reject_duplicates`、`ensure_index`、`ensure_index_with_comment`、`build_mysql_add_index_ddl`、`DEFAULT_DUPLICATE_SAMPLE_LIMIT`）<br>种子（`Seed`、`Seeder`、`Seeders`、`NamedSeeders`）<br>`seaorm-migration` 下的迁移（`sea_orm_migration`、`async_trait`、`MigrationLock`、`MigrationState`、`SeaOrmMigrations`、`NamedMigrations`、`PluginMigrations`、`PRIORITY_AUDIT`、`PRIORITY_ACCOUNTS`、`PRIORITY_PLUGIN`、`SerializedMigration`、`RollbackError`、`migrate_serialized`、`down_serialized`、`load_app_migration_models`、`app_pending_migrations`、`registered_plugin_migrations`、`is_registered_plugin_migration`）<br>`seaorm-object-store` 下的附件列（`Attachment`）<br>`testing` feature 下的子模块 `testing` |
| `kxed::plugins::webhook`<br>[验签与投递](../../crates/plugins/docs/WEBHOOK.md)<br>`webhook` | `WebhookPlugin`、`WebhookCapability`、`SignedWebhookOutbox`、`WebhookSigner`、`WebhookSignerResolver`、`WebhookDeliveryAuthorizer`、`WebhookAuthDecision`、`mask_headers`、`mask_header_map`、`is_sensitive_header_name`、`REDACTED_HEADER_VALUE`、`MemoryWebhookOutboxStore`、`WebhookOutboxStore`、`WebhookOutboxRecord`、`WebhookEnqueueRequest`、`WebhookAttemptRecord`、`WebhookDeliveryStatus`、`WebhookBackoffPolicy`、`OutboxTickReport`、`WebhookDeliveryRequest`、`WebhookDeliveryResponse`、`WebhookTransport`、`WebhookTransportError`、`WebhookOutboxError`、`WebhookEvent`、`WebhookEventHook`、`WebhookEventKind`、`WebhookEventSink`<br>入站模块 `inbound`（`InboundAuthMode`、`InboundWebhookCredential`、`InboundWebhookCtx`、`InboundWebhookError`、`InboundWebhookSecretResolver`、`InboundWebhookVerifier`、`InboundClaimOutcome`、`InboundDedupeStore`、`MemoryInboundDedupeStore`、`verify_inbound_webhook`、`verify_inbound_webhook_at`、`is_constant_time_eq`）<br>另有 `http-client` 下的 `HttpWebhookTransport` 与 `webhook-sql` 下的 `SqlWebhookOutboxStore`、`SqlInboundDedupeStore`、`claim_inbound_dedupe_in_tx`、`inbound_dedupe_migrations`、`prune_expired_inbound_dedupe`、`WEBHOOK_INBOUND_DEDUPE_TABLE`、`WebhookTables`、`WebhookTablesError`、`webhook_outbox_migrations`、`webhook_outbox_migrations_with_tables`、`WEBHOOK_OUTBOX_TABLE` |

`task`、`event`、`resident`、`dispatch` 以及启用 SeaORM 驱动后的 `audit`、`tenant`、`lock_version` 同时存在于宏命名空间与模块命名空间，互不冲突。各内置能力的底层 `Plugin` 与 `Settings` 类型不经门面重导出，自定义组装请直接依赖对应 capability crate。上表由 `docs-check` 对照源码导出逐名核验。

prelude 只放写 handler、Task、Resident 与监听服务时常用的名字：

| 类别 | 名字 |
|---|---|
| 宏 | `dispatch`、`event`、`handles`、`on`、`resident`、`task`、`query`、`mutation`、`subscription`，`Serialize`、`Deserialize`、`Validate`、`CallFailure` 与 `ConfigSection` derive |
| 类型 | `App`、`AppCtx`、`AppErr`、`SideEffectFailure`、`ConfigLoader`、`ConfigSection`、`DispatchError`、`TaskCtx`、`NormalTask`、`TaskFailure`、`CronSchedule`、`CronMisfire`、`CronOverlap`、`Resident`、`Handles`、`ResidentCtx`、`Socket`、`Msg`、`Topic`、`Conn`、`CloseReason`、`Command`（trait 与 derive）、`Output`、`usage_error`，以及启用 SeaORM 驱动时的记录绑定 `Found` |
| 匿名引入的 trait | `AppCtxAccess`（含 `ctx.http_drain_signal()`）、`AppCtxCrypto`（`ctx.app_key()`、`ctx.app_keyring()`、`ctx.crypto()`、`ctx.signer()`、`ctx.webhook::<S>()`、`ctx.encrypt_secret*`、`ctx.decrypt_secret*`）、`AppCtxSite`、`AppCtxTasks`、`AppCtxEvent`、`AppCtxResidents`（`ctx.resident(id)`、`ctx.residents()`）、`AppCtxProcedures`（`ctx.call(..)`、`ctx.system()`、`ctx.is_dry_run()`、`ctx.expected_version()`）、`AppCtxPush`、`AppCtxPublish`、`AppCtxPresence`、`AfterSideEffect`、`CallFailure`、`ExposeSecret`、`WsExt`，打开 `auth`、`batch-ingest`、`cache`、`client-meta-device`、`client-meta-ip`、`delivery`、`domain-events`、`http-client`、`i18n`、`ledger`、`livecell`、`mail`、`notify`、`object-store`、`redis`、`rollups`、`search`、`security`、`session`、`settings`、`site-mount`、`state-machine`、`templates`、`seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` feature 时另有 `AppCtxAuth`（`ctx.default_guard()`、`ctx.password_verifier()`、`ctx.auth_sessions()`、`ctx.auth_sessions_of(guard)`、`ctx.two_factor_login()`、`ctx.two_factor_login_of(guard)`、`ctx.totp_setup(accounts)`、`ctx.totp_setup_of(guard, accounts)`、`ctx.recent_auth()`，再启用 SeaORM 驱动时的 `ctx.accounts()`）、`AppCtxBatchIngest`（`ctx.batch_ingest()`）、`AppCtxCache`（`ctx.cache()`、`ctx.cache_scope()`）、`AppCtxDevice`（`ctx.device_detector()`）、`AppCtxDelivery`（`ctx.delivery()`）、`AppCtxDomainEvents`（`ctx.domain_events()`）、`AppCtxFeatures`（`ctx.features()`）、`AppCtxHttp`（`ctx.http()`）、`AppCtxI18n`（`ctx.i18n()`、`ctx.site_i18n()`、`ctx.i18n_for_site(..)`）、`AppCtxIp`（`ctx.ip_info(ip)`）、`AppCtxLedger`（`ctx.ledger()`）、`AppCtxLivecell`（`ctx.livecell()`，再开 `livecell-fly` 时的 `ctx.fly_accounts()` 与 `ctx.fly_two_factor()`，再开 `livecell-object-store` 时的 `ctx.livecell_uploads()`）、`AppCtxMail`（`ctx.mailer()`）、`AppCtxNotify`（`ctx.notify(..)`、`ctx.notifications(..)`）、`AppCtxNsh`（`ctx.nsh()`）、`AppCtxObjectStore`、`AppCtxRedis`（`ctx.redis()`）、`AppCtxRollups`（`ctx.rollups()`、`ctx.rollup_mark::<R>(..)`、`ctx.report_cutoff()`）、`AppCtxSearch`（`ctx.search()`）、`AppCtxRateLimiter`（`ctx.rate_limiter()`）、`AppCtxSession`（`ctx.session_scope()`、`ctx.session_reader()`）、`AppCtxSettings`（`ctx.settings::<T>()`、`ctx.save_settings(..)`）、`AppCtxSiteMount`（`ctx.site_mount()`）、`AppCtxStateMachine`（`ctx.state_machine()`）、`AppCtxTemplates`（`ctx.render_template(..)`）、`AppCtxDatabase`（`ctx.db()`、`ctx.db_of(name)`、`ctx.db_dialect()`、`ctx.db_connections()`、`ctx.transaction(attempts, work)`、`ctx.transaction_of(name, attempts, work)`、`ctx.transaction_for(options, work)`、`ctx.timed_transaction_of(name, options, work)`）、`AppCtxList`（`ctx.list(spec, &input)`）、`PaginateJson`（`find()` 链上的 `paginate_json`、`cursor_json`、`cursor_json_desc`）、`TenantScoped`（泛型代码的 `E::scoped(&ctx)`）、`FilePartStore`（`file.store(&stores, &path)`）、`BeginWrite`（开启 `task-sql` 或 `task-sqlite`、`task-postgres`、`task-mysql` 时 sea-orm 连接上的 `db.begin_write()`，`.within(&txn)` 的事务用它开） |
| 其他 | `tokio`、`Json`、`Form`、`Path`、`Query`（解析拒绝见[第 5.1 节](#51-http)），分页 `PageQuery`、`CursorQuery`、`Collection`，procedure 类型 `Streamed`、`TaskRef`、`error_code`、`UploadRef`、`Id`、`WithId`、`ListInput`、`FilterRule`、`FilterOp`、`FilterMatch`、`OptionsInput`，`ToSchema` 与 `utoipa`，连接与多站点元信息 `ClientIp`（可信代理见[第 3.2 节](#32-官方插件和请求-pipeline)，`bucket()` 聚合来源）、`RequestOrigin`（`scheme`/`host`/`origin`/`url_builder`/`resolve_path`）、`RequestScheme`（`Http`/`Https`）、`PeerAddr`、`RawRequestUri`、`HostCaptures`、`SitePolicy`、`SiteAuthPolicy`、`SiteSessionPolicy`、`SiteSessionCookieOverride`、`SiteSameSite`、`SiteSecurityPolicy`、`SiteCsrfPolicy`、`SiteLocalePolicy`、`SiteTemplatePolicy`，路由方法 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`，统一授权契约 `AccessPrincipal`、`AccessResource`、`ActionSet`、`AuthContext`、`Authorizer`、`AuthzDecision`、`AuthzError`、`FilterPlan`、`PrincipalUid`、`RouteAuthDecl`，多租户 `tenant_route`、`CurrentTenant`，加密与验签 `Cookies`、`Cookie`、`require_signature`、`VerifiedWebhook`、`WebhookSource`、`WebhookScheme`，错误上报 `ErrorEvent`、`ErrorReporter`，`StatusCode`，`Bytes` |

匿名引入的 trait 仅挂载上下文方法，不占用用户类型命名空间；未注册对应插件时调用其方法统一返回 500 `state_not_registered`。`kxed::prelude::tokio` 即 tokio 本身，prelude 与门面均不暴露任何 Fabric 节点层 API。

### 示例与多进程验证

全部可运行示例清单见 [`examples/README.md`](../../examples/README.md)，界面组件行为见 [`LIVECELL.md`](../../crates/livecell/docs/LIVECELL.md) 与 [`FLY.md`](../../crates/livecell/docs/FLY.md)。其中三个示例直接承担真实多进程门禁验证：

- **[`examples/full-backend`](../../examples/full-backend)（`cargo xtask task-cluster-smoke`）**：双进程 `placement.quorum=2` 验证跨节点 Task 查询/取消、亲和 Task 检查点与推迟、执行者 SIGKILL 后接管续跑，以及 Cron 跨节点取消不复活。
- **[`examples/livecell-cluster`](../../examples/livecell-cluster)（`cargo xtask livecell-cluster-smoke`）**：验证多进程 Pinned 会话归址、跨节点透明转发、共享对象存储上传与节点故障后的快照重挂。
- **[`examples/fly-tenant`](../../examples/fly-tenant)（`cargo xtask fly-cluster`）**：验证多租户后台登录、行级权限隔离与跨节点会话重挂。

### 2.1 命令进程

同一个应用二进制根据启动参数自动进入常驻服务、离线命令或启动档命令进程：

```mermaid
flowchart TD
    bin["应用 binary 入口 #[kxed::main]"] --> arg{"命令行参数"}
    arg -->|"无参数或 serve"| srv["服务进程：按原配置启动 Fabric 与全部 Plugin，接流量并监听信号"]
    arg -->|"离线档子命令（about / routes / config check 等）"| off["不启动应用插件，按命令读取声明、处理文件或请求远端管理端口"]
    arg -->|"启动档子命令（stat / migrate / task / auth 等）"| cmd["命令进程：裁剪执行面配置（关公网端口、Task 执行、Resident 承载与集群加入）"]
    cmd --> boot["启动全部 Plugin（注入 CommandProcess 标记） -> 执行 check/run -> 逆序停机退出"]
```

启动档命令复用服务进程的同一份配置加载器，但在启动前强制覆盖以下执行面配置：

- 将 `tasks.execution.enabled`、`tasks.scheduling.enabled`、`residents.hosting.enabled`、`server.public.enabled` 全部置为 `false`。
- 清空 `fabric.seeds`、`fabric.cluster.bind`、`fabric.gossip.bind`，将 `fabric.discovery.mode` 设为 `"none"`，将 `expected_nodes` 与 `quorum` 设为 `1`，并清空 `fabric.psk*`、各 `advertise`、`pod_ip` 与 `fabric.advertise_cidr`。
- 将 HTTP 绑到 `127.0.0.1:0`，关闭独立运维端口与独立 WebSocket 端口，清空 `server.addr_file`，且跳过 `App::cron` 计划注册。

因此命令进程不接外部流量、不跑后台任务、不承载 Resident、也不加入集群；已注册插件照常启动并可通过框架状态 `CommandProcess` 识别当前环境（如 Search 停用后台 relay、SeaORM 跳过自动迁移、Livecell 不起转发器）。

在命令进程中调用各能力的结局如下：

| 调用接口 | 命令进程内的行为与返回 |
|---|---|
| `ctx.submit(task)`、`TaskService` 死信与 Cron 管理 | 正常生效：写入共享 Task 存储，交由在线的服务进程领取执行 |
| `ctx.emit(event)` | `durable` 订阅者正常写入持久 Task；仅有普通或 `every_process` 订阅者时返回 `EmitError::Emit(Reject::Closed)`（code `closed`，退出 69）；混合订阅时命令成功并写 warn；带 `.within(..)` 时提交后由服务进程统一派发 |
| `ctx.push(uid, event)` | 拒绝：返回 `Rejected(Reject::Closed)`（503 `closed`，退出 69）；命令进程没有任何连接 |
| `ctx.broadcast(topic, event)` | 拒绝：返回 `Rejected(Reject::Closed)`，同上 |
| `ctx.resident::<R>(id)` 的 `call` 与 `notify` | 拒绝：立即返回 `ResidentCallError::Closed`（code `resident_closed`，退出 69），不等待重试 |
| `#[dispatch]` 函数 | 拒绝：返回 `DispatchError::NoExecutor`（code `dispatch_no_executor`，退出 69），不在命令进程自己的状态上执行函数体 |
| `is_online`、`online_count`、`topic_members` | 返回空视图（`false`、`0`、空列表），结束时向 stderr 输出一行提示（`--json` 下不输出） |
| 进程内 Moka `Cache`、`RateLimiter`、内存 `ObjectStore` | 只作用于命令进程自己的副本，进程退出即销毁，服务进程不可见；切为 Redis 或外部存储时读写共享数据 |

官方内建运维命令遇到未共享的进程内存储时一律以退出码 69 拒绝执行（不伪造空列表）：

- 无共享 Task 存储（未打开存储、显式内存模式或 `sqlite::memory:`）时，`task`、`cron` 与本机 `stat` 拒绝执行。
- 认证或会话采用内存后端时，`auth` 与 `session` 命令拒绝执行。
- `database.url` 为内存 SQLite 时，`migrate`、`search` 与 `fly` 命令拒绝执行；自定义数据库命令可在开头调用 `DatabaseCapability::require_shared(ctx)?` 复用同一检查。

## 3. App 组合根

单个进程内同时只运行一个 `App` 实例，所有协议监听、状态依赖与插件都在 `App` 上装配：

| Builder 方法 | 作用与约束 |
|---|---|
| `routes` | 用 kxed `Router` 挂载 HTTP 路由与 WebSocket 路由 |
| `http_router` | 合入原生底层 `CoreRouter` 或 `GrpcRoutes`（丢弃传入 Router 自带的 fallback；需保留其 fallback 作全局兜底时在 `routes` 内调 `Router::merge_http`） |
| `ws` | 注册自定义 WebSocket 处理函数 `Fn(Ws) -> Future<Output = Result<(), AppErr>>` |
| `tcp(name, TcpService)` | 注册具名业务 TCP 监听，配置 codec、单帧上限与可选监听地址（[第 6.1 节](#61-业务-tcp)） |
| `udp(name, UdpService)` | 注册具名业务 UDP 监听与数据报处理函数（[第 6.2 节](#62-业务-udp)） |
| `config(ConfigLoader)` | 指定配置来源，默认 `ConfigLoader::new()`（加载 `config/**/*.toml`、环境覆盖、`.env*` 与 `KXED__*`，见 [配置参考](CONFIGURATION.md#来源与优先级)） |
| `provide(value)` / `provide_with(\|config\| ..)` | 免写 Plugin 注入单例状态；同类型重复注入或与插件状态撞型时，预检与 `start` 均报 `plugin state .. is provided by both ..` |
| `config_rule(\|config\| ..)` | 注册同步应用级配置校验闭包，在 `config check` 与 `start` 中双重执行 |
| `webhook::<S>()` | 登记入站 Webhook 来源，在预检与启动期提前核验 `webhooks.<name>` 密钥合法性（见[加密与签名](#加密与签名)） |
| `uses_config::<S>()` | 声明应用代码自行读取某个插件配置段，使其通过严格命名空间归属检查 |
| `plugins_with(\|config\| async { .. })` | 异步构造需先连库才能实例化的插件元组；离线命令仅按返回类型做静态配置检查，启动档命令与服务进程执行该闭包 |
| `version` | 设置应用版本号，写入 `kxed_build_info{app_version}` 与启动日志 `kxed ready` |
| `revision` | 设置业务应用 VCS 修订号，写入 `kxed_build_info{revision}`、`about` 与启动日志 `kxed ready`（未传时回退使用编译期冻结的 `KXED_BUILD_REVISION`） |
| `http_bind`、`ws_bind`、`management_bind` | 在代码内覆盖公网 HTTP、独立 WebSocket 与独立运维端口的绑定地址 |
| `task_store` / `task_concurrency` | 注入自定义 `TaskStore`；覆盖本进程 Normal Task 并发度（`1..=4096` 且不小于 `tasks.map.per_root_in_flight`） |
| `cron(schedule, task)` / `cron_named(name, schedule, task)` | 登记静态 Cron 计划，全部插件就绪后按序同步到存储并自动退役已删计划（动态计划名请在运行后调 `declare_cron`） |
| `udp_idle_timeout` | 覆盖 UDP Presence 绑定空闲超时（`> 0` 且 `<= 1h`） |
| `metrics_renderer` / `metrics_text` | 向 `/metrics` 末尾追加自定义文本指标（回调在异步 worker 上同步运行，严禁阻塞或查库） |
| `maintenance_page(\|message\| ..)` | 定制维护模式下的 503 响应内容（重复注册返回 `DuplicateState`） |
| `plugin` / `plugins` / `declare_plugin::<P>()` | 注册单个自定义插件、插件集合，或仅按类型声明插件供配置预检识别 |
| `logging(Logging)` / `without_logging()` | 定制或关闭 `run` / `supervise` 默认安装的全局日志订阅器（[第 14 节](#14-可观测性)） |
| `report_errors` / `dont_report` / `report_sample` | 注册脱敏错误上报器、忽略指定错误码、设置采样率（`0..=1`） |
| `check_config()` | 不起插件不绑端口，静态校验全量配置、公网暴露安全基线与未认领配置段，返回 `ConfigReport` |
| `run` / `supervise` / `start` | `run` 分发命令行或阻塞运行至停机信号（配置错误退出 78）；`supervise` 返回带信号句柄的 `Supervised`；`start` 返回嵌入式 `Running`（不装日志） |

装配期冲突拦截、声明分工与运行句柄规则如下：

- **单值方法防重与路由冲突拦截**：`config`、`version`、`http_bind` 等单值设置器重复调用返回 `App::<method> was called more than once; each App takes a single <method>`（`metrics_text/metrics_renderer` 共槽）。路由冲突与分组违例在 `config check` 与 `start` 统一返回结构化错误：同路径 WS 重复返回 `duplicate WebSocket route <path>`，HTTP 冲突返回 `conflicting HTTP route <path>: ..`，原生路由合并冲突返回 `conflicting http router: ..`，路径漏前导斜杠返回 `path <path> must start with '/'`。
- **宏登记声明、Builder 负责接线**：`#[task]`、`#[event]`、`#[on]`、`#[dispatch]`、`#[resident]`、`#[handles]` 通过编译期 `inventory` 自动收集并在 `start` 一次性核验重名、上限（`MAX_STORE_DECLARATIONS = 1024`）与 128 位事件编码碰撞；监听、路由、插件与 Cron 排程通过 `App` 方法显式接线。
- **预检与运行句柄 `Running`**：`./app config check` 直接输出 `check_config()` 报告（详见 [配置预检](CONFIGURATION.md#配置预检)）。`App::start()` 返回的 `Running` 提供各协议实际监听地址与 `app() -> &AppCtx`；配置 `server.addr_file` 后，就绪瞬间以原子 rename 写出包含全部端口与 `pid` 的 JSON 文件供 `AddrFile::read` 读取。
- **预留探针路径保护**：框架保留 `GET /healthz`（存活）、`GET /readyz`（就绪）与 `GET /metrics`（指标）的全部 HTTP 方法，绕过业务鉴权并受独立 4096 字节与 5 秒超时保护。`/readyz` 未就绪返回 503，首行是 `not ready`，后续输出 `reason: <原因>`（涵盖 `starting`、`draining`、`fabric not accepting`、`plugin <name>`、`plugin admission closed`、`health check <name>`、`placement degraded`、`resident takeover pending`、`runtime task failed`、`transport task exited`）；`App::health_check` 连败达阈值软摘除，恢复即回 200。

### 3.1 Plugin 系统

默认组装、底座顺序与独立 SPI 边界如下：

- **统一容器与底座分层**：`App::new()` 在同一个 `PluginManager` 中装配 Presence、Event、Resident、Task、RuntimeView、Mailbox 与 Transport。`FabricKernel` 作为更底层的通信底座先于所有 Plugin 启动、晚于所有 Plugin 停止，不出现在 `Running::plugin_statuses()` 中。
- **静态类型身份与公开 SPI**：每个 Plugin 以自身具体 Rust 类型为唯一标识（多实例用 newtype 包装）。不走门面组装时，可直接调用 `kxed-core` 的 `PluginRegistry`、`PluginManager`、`PublicHttpGraphs`、`SealedHttpPipeline` 与 `WsRoutes` 完整复现生命周期。

`Plugin` trait 包含 3 个静态判定方法与 7 个运行期生命周期钩子：

| 钩子方法 | 上下文参数 | 阶段职责与约束 |
|---|---|---|
| `declare` | `&mut PluginDeclaration` | 注册期声明强依赖 `require::<P>()`、能力契约 `require_capability` / `provide_capability`、软顺序 `after::<P>()`、停机屏障 `completion_barrier` 及预检共享元数据 `publish(value)` |
| `process_local_surfaces` | `&ProcessLocalProbe` | 静态上报当前配置下选用的进程内存储面，交由 `ProcessTopology::check_process_local` 拦截多节点状态分裂 |
| `check_config` / `check_type_config` | `&ProcessLocalProbe` | 不连外部服务，仅凭配置与构造参数静态校验合法性（`check_type_config` 为无 `self` 关联函数，供 `plugins_with` 与 `declare_plugin` 预检调用） |
| `build` | `&mut PluginBuild` | 同步读取校验配置并注入同步状态，严禁绑定端口或派生协程 |
| `start` | `PluginRun` | 按依赖正序建立连接池、注入异步状态、派生受管任务并挂载 HTTP 中间件层 |
| `ready` | `PluginRun` | 执行真实外部依赖连通性探测；HTTP 流水线封存 `seal_http_pipeline` 仅在此阶段可用 |
| `begin_drain` | `PluginStop` | 按逆拓扑第一轮通知停止接纳新工作，但保持底层资源可用供上游排空 |
| `drain` | `PluginStop` | 按逆拓扑第二轮等待本插件在途工作自然结束 |
| `shutdown` | `PluginStop` | 按逆拓扑释放连接与句柄；无论前序插件是否超时失败都必定执行，超时阶段记录在 `abandoned()` |

跨阶段误调 `provide` 或 `seal_http_pipeline` 返回 `PluginError::WrongPhase`；三类运行上下文均提供 `require_state::<T>() -> PluginResult<Arc<T>>`。

#### 六阶段退出

完整生命周期为 `build -> start -> ready -> begin_drain -> drain -> shutdown`：

- **两轮逆序分离**：全图先逆序跑完所有插件的 `begin_drain`（总预算占剩余时间的 25% 并按插件数均分，防止单个慢钩子吞掉后续排空时间），再逆序执行 `drain`。
- **超时宽限与图校验**：单阶段超时先触发 `stop_token()` 再留 `min(250ms, 预算 10%)` 宽限；启动前静态拦截重复插件、缺失依赖与环路，Transport 固定置于图末以便停机最先摘监听，`start` / `ready` 失败自动逆序回滚已启动节点。

#### service task 与 work task

插件后台异步任务受统一配额与健康联动管理：

- **常驻 `spawn` 与动态 `tasks()`**：`PluginRun::spawn(name, future)` 在全图 ready 后先做一次受控预轮询（早退或报错立即回滚启动），运行期异常退出或 panic 会将 `PluginHealth` 置为 failed 并摘除 `/readyz`。动态任务通过 `PluginRun::tasks()`（单插件上限 1024 个）在健康期派生，停机超时自动 abort 并逐一 join。
- **非阻塞轮询铁律与 `detachable`**：任何异步 handler 与受管任务单次 `poll` 严禁执行同步阻塞 I/O 或长锁。需在请求取消后继续跑完收尾的协程使用 `PluginTasks::detachable`（正常等待零额外开销，请求中途丢弃时自动移交受管池兜底）。

#### PluginTasks::spawn_blocking

同步重计算或阻塞系统调用必须放入有界阻塞池 `PluginTasks::spawn_blocking`（工作线程数 `1..=32`，全局排队上限 `1024`，满队同步返回 `PluginError`）：

- **句柄丢弃不取消**：客户端断连丢弃外层请求后，已入队的闭包仍会执行并占满配额；需按请求限流时应把信号量许可移入闭包内持有。
- **不可抢占与停机边界**：Rust 无法强行中断已开始运行的同步 `FnOnce`，闭包自身必须限制最大耗时。停机到期后框架取消未开始的排队项，对仍在运行的闭包不再等待（记录超时后继续释放其余插件，闭包捕获的值随其自然返回后析构）。

#### task 失败记录与停机预算

故障留痕与全局停机切片规则如下：

- **有界故障历史**：单条失败信息按 UTF-8 边界截断至 1024 字节，每类最多保留 64 条（停机超时保留独立专槽不被普通错误挤出），累计总数由饱和计数器导出。
- **共享截止线与屏障豁免**：插件默认共享 12 秒 `shutdown_timeout`，钩子可用 `slice(fraction, floor)` 细分剩余时间。关闭阶段另有最短清理窗口。

| 停机阶段条件 | 框架处置行为 |
|---|---|
| 排空耗尽共享时间 | 仍按逆序调用剩余钩子。进入 `shutdown` 时，截止时间取原截止时间与当前时刻加 `min(shutdown_timeout, 3s)` 的较晚者 |
| 前一插件关闭占满时间 | 每次开始 `shutdown` 钩子时，再保证至少 `min(shutdown_timeout, 500ms)` 可用于清理。各插件依次执行，实际耗时可能超过共享目标 |
| 常规钩子超时被取消 | 记录 `PluginError::LifecycleTimeout{plugin, phase, timeout}` 并计入退出错误 |
| 注册了 `CleanupBarrier::Drain` 或 `Shutdown` 的核心插件 | 豁免外层截断，由内部 Transport 与双门控 Task 屏障自行完成强制 abort 与逐个 join |
| `PluginManager` 全部清理完毕 | `FabricKernel` 使用独立的 3 秒预算收口底层会话、成员与内部协程 |

#### activation、admission 与 operational

运行时内部通过三个独立布尔门控协调启停时序：

- **`activation`**：全图通过 `ready` 且常驻任务预检无误后开启，放行后台服务循环。
- **`admission`**：控制是否接纳新入站网络请求与外部新提交的根 Task，停机第一步立即关闭。
- **`operational`**：保持底层连接池与内部子任务通道可用，支撑已接纳请求与任务图在排空窗口内顺利收尾。

### 3.2 官方插件和请求 pipeline

在 [插件索引](../../crates/plugins/docs/README.md) 查 feature、注册类型和配置段。打开 feature 后，还要用 `App::plugin(..)` 注册实例。

#### 插件错误

在返回 `AppErr` 的函数中用 `?` 传播插件错误，框架保留 `CallFailure` 的分类。数据库、对象存储、会话与登录的状态码见[错误速查](ERRORS.md)。

| 错误 | 变体 | HTTP 状态 | code |
|---|---|---|---|
| `CacheError` | `Unavailable`：读或幂等写失败、命令未发出即被拒或进程内锁表已满（`NotExecuted`） | 503 | `cache_unavailable` |
| `CacheError` | `Indeterminate`：Redis 后端 `increment` 或 `insert_if_absent` 发出后断连超时，不可盲目重发（`Indeterminate`） | 504 | `cache_indeterminate` |
| `CacheError` | `LockTimeout`：`block` 在等待窗口内未拿到锁，确定未执行（`NotExecuted`） | 503 | `cache_lock_timeout` |
| `CacheError` | `ValueTooLarge`、`KeyTooLarge`、`NotACounter`、`InvalidArgument` | 413、400、409、400 | `cache_value_too_large`、`cache_key_too_large`、`cache_type_mismatch`、`cache_invalid_argument` |
| `DeviceLeaseError` | `Taken`、`Lost`、`Conflict`：操作权在别处、本机租约被顶替或抢占 CAS 冲突（均为 `Settled`） | 409 | `device_lease_taken`、`device_lease_lost`、`device_lease_conflict` |
| `DeviceLeaseError` | `Cache`：透传底层缓存的状态码与机器码 | 同 `CacheError` | 同 `CacheError` |
| `RedisError` | `Unavailable`：经 `redis_error_of` 归类的未执行连接类错误（`NotExecuted`） | 503 | `redis_unavailable` |
| `RedisError` | `Indeterminate`：命令发出后超时、断连或无法判定是否已执行（`Indeterminate`） | 504 | `redis_indeterminate` |
| `RedisError` | `Rejected`、`NotFound`（两者均为 `Settled`） | 500、404 | `redis_rejected`、`not_found` |
| `SearchError` | `Unavailable` | 503 | `search_unavailable` |
| `SearchError` | `InvalidRequest`（message 直接面向调用方说明原因） | 400 | `search_invalid_request` |
| `SearchError` | `Unsupported`、`Engine`（`Engine` 响应体固定为 `internal error`，详情只写日志） | 501、500 | `search_unsupported`、`search_failed` |
| `FeaturesError` | `Denied`：`require_feature` 判定当前请求未命中开关，返回带 code 的 404 | 404 | `feature_denied` |
| `FeaturesError` | `InvalidScope`、`OverridesExhausted`（覆盖表行数达上限） | 400、409 | `feature_invalid_scope`、`feature_overrides_exhausted` |
| `FeaturesError` | `Unavailable`：开关表所在数据库不可达（`NotExecuted`） | 503 | `feature_unavailable` |
| `FeaturesError` | `UnknownFeature`（未声明的开关名）、`Storage`、`NotRegistered` | 500 | `feature_not_registered`、`feature_failed`、`state_not_registered` |
| `IpError` | `CountryDenied`：`require_country` 判定来源国家不在白名单或查无记录 | 403 | `ip_country_denied` |
| `IpError` | `Lookup`：MMDB 记录损坏无法解码 | 500 | `ip_lookup_failed` |
| `SettingsError` | `VersionConflict`：乐观锁版本号不匹配，未写入（`Settled`） | 409 | `settings_version_conflict` |
| `SettingsError` | `TooLarge`：序列化后超出 `MAX_SETTINGS_BYTES` | 422 | `settings_too_large` |
| `SettingsError` | `NestedDecodeFailed`：存储中的嵌套对象无法按当前类型解析，拒绝保存并保留原版本（`Settled`，消息指明失败键名） | 422 | `settings_nested_decode_failed` |
| `SettingsError` | `Unavailable`：连接获取失败或被锁等待/死锁拒绝，未生效（`NotExecuted`） | 503 | `settings_unavailable` |
| `SettingsError` | `Indeterminate`：保存语句发出后断连，需重读核对版本后再决定是否重试 | 504 | `settings_indeterminate` |
| `SettingsError` | `Storage`（响应体固定为 `internal error`） | 500 | `settings_failed` |
| `NotifyError` | `Unavailable` | 503 | `notify_unavailable` |
| `NotifyError` | `InvalidRequest` | 400 | `notify_invalid_request` |
| `NotifyError` | `Storage`、`BatchFailed`、`NotRegistered` | 500 | `notify_failed`、`state_not_registered` |
| `WebPushError` | `InvalidConfig`、`InvalidSubscription`、`InvalidRequest`、`PayloadTooLarge`、`CryptoFailed`、`Rejected` | 422、413、500、502 | `notify_invalid_config`、`notify_invalid_subscription`、`notify_invalid_request`、`notify_webpush_too_large`、`notify_webpush_failed`、`notify_webpush_rejected` |
| `WebPushError` | `RateLimited`、`Unavailable`（`NotExecuted`）、`Timeout`（`Indeterminate`） | 503、504 | `notify_webpush_rate_limited`、`notify_webpush_unavailable`、`notify_webpush_timeout` |
| `FcmError` | `InvalidConfig`、`InvalidRequest`、`Denied`、`Rejected`、`CryptoFailed` | 422、502、500 | `notify_invalid_config`、`notify_invalid_request`、`notify_fcm_denied`、`notify_fcm_rejected`、`notify_fcm_failed` |
| `FcmError` | `RateLimited`、`Unavailable`（`NotExecuted`）、`Timeout`（`Indeterminate`） | 503、504 | `notify_fcm_rate_limited`、`notify_fcm_unavailable`、`notify_fcm_timeout` |
| `SmsError` | `InvalidRequest`、`Rejected`、`Uncertain`、`ProviderFailed`（均 `Settled`，绝不重试） | 422、502、504、500 | `notify_invalid_request`、`notify_sms_rejected`、`notify_sms_timeout`、`notify_sms_failed` |
| `SmsError` | `Unavailable`（`NotExecuted`，明确未执行允许退避重试） | 503 | `notify_sms_unavailable` |
| `TusError` | `UnsupportedVersion`、`UnsupportedMediaType`、`InvalidHeader`、`InvalidMetadata`、`UnsupportedChecksum`、`ChecksumMismatch`、`TooLarge`、`OffsetConflict`、`NotFound`、`Forbidden`、`Rejected`、`ReadOnly`、`MultipartUnsupported` | 412、415、400、460、413、409、404、403、501 | `object_store_tus_version_unsupported`、`object_store_tus_media_type_unsupported`、`object_store_invalid_tus_header`、`object_store_invalid_tus_metadata`、`object_store_tus_checksum_unsupported`、`object_store_tus_checksum_mismatch`、`object_store_tus_too_large`、`object_store_tus_offset_conflict`、`object_store_tus_not_found`、`object_store_tus_forbidden`、`object_store_tus_rejected`、`object_store_write_forbidden`、`object_store_tus_multipart_unsupported` |
| `TusError` | `Busy`、`SessionUnavailable`（`NotExecuted`）、`InvalidConfig`、`SessionFailed`、`Store`（透传） | 503、500、透传 | `object_store_tus_busy`、`object_store_tus_unavailable`、`object_store_invalid_tus_config`、`object_store_tus_failed`、透传 |
| `AuthError` | `Invalid`、`Unauthorized`、`Capacity` | 400、401、429 | `auth_invalid_request`、`unauthorized`、`auth_capacity_exceeded` |
| `AuthError` | `Unavailable` | 503 | `auth_unavailable` |
| `PasswordVerifyError` | `InputTooLong`、`HashRejected` | 400、500 | `password_too_long`、`password_hash_rejected` |
| `PasswordVerifyError` | `Busy`、`Unavailable` | 503 | `password_busy`、`password_unavailable` |
| `TotpError` | `InvalidSecret`、`Unavailable`（系统熵源不可用，`NotExecuted`） | 500、503 | `totp_invalid_secret`、`random_unavailable` |
| `AuthzError` | `Unauthenticated`、`Forbidden`、`Unavailable`、`AuthorizerNotRegistered`、`EntityAlreadyExists`、`InvalidEntityUid` / `InvalidSystemCall` / `InvalidRouteAuthDecl`、`AlreadySet` / `FilterTranslation` / `Schema` / `Internal` | 401、403、503、500、409、400、500 | `unauthorized`、`forbidden`、`authorization_unavailable`、`auth_authorizer_not_registered`、`auth_entity_conflict`、`invalid_request`、`internal_error` |
| `CsrfError` | `Rejected`、`Unavailable` | 403、503 | `csrf_token_mismatch`、`csrf_unavailable` |
| `RateLimitError` | `Limited`：超出限流配额，附向上取整秒数 `Retry-After`（`Settled`） | 429 | `rate_limited` |
| `RateLimitError` | `Unavailable`：Redis 超时报错或本地计数表满，附 `Retry-After: 1`（`NotExecuted`，业务未执行） | 503 | `rate_limit_unavailable` |
| `LedgerError` | `ForeignGroup`、`PlacementUnavailable`、`FenceStale`、`Indeterminate`、`Shutdown` | 421、503、409、503、503 | `ledger_foreign_rejected`、`ledger_placement_unavailable`、`ledger_fence_stale`、`ledger_commit_indeterminate`、`ledger_closed`。遇到 `ledger_commit_indeterminate`，先[查询原单](ERRORS.md#写请求收到-503-或-504) |
| `LedgerError` | `Store`：透传底层 `StoreError` 状态码与机器码（`FenceStale` / `Unavailable` / `Corrupted` / `Io` / `Conflict`） | 409、503、500、500、409 | `ledger_fence_stale`、`ledger_store_unavailable`、`ledger_store_internal`、`ledger_store_failed`、`ledger_store_conflict` |
| `ConsensusError` | `NotLeader`、`NoQuorum`、`Draining`、`NotStarted`、`Transport`、`TransferFailed`（均为 `NotExecuted`） | 503 | `consensus_not_leader`、`consensus_no_quorum`、`consensus_draining`、`consensus_not_started`、`consensus_transport_failed`、`consensus_transfer_failed` |
| `ConsensusError` | `Timeout`、`LeadershipLost`（提案在途超时或切主，均为 `Indeterminate`） | 504 | `consensus_timeout`、`consensus_leadership_lost` |
| `ConsensusError` | `Codec`、`Config`、`Storage`、`Snapshot`（均为 `Settled`） | 400、400、500、500 | `consensus_codec_failed`、`consensus_config_failed`、`consensus_storage_failed`、`consensus_snapshot_failed` |
| `BatchIngestError` | `Overloaded`、`Draining`、`DeadlineExceeded`、`BackendUnavailable`、`Closed`（均为 `NotExecuted`） | 503 | `batch_ingest_busy`、`batch_ingest_draining`、`batch_ingest_timeout`、`batch_ingest_unavailable`、`batch_ingest_closed` |
| `BatchIngestError` | `BackendIndeterminate`（批量落盘或回滚结果不明，`Indeterminate`）、`UndeliveredDeadlineExceeded`（刷批或停机排空超时且仍有未交付记录，`Indeterminate`） | 500、503 | `batch_ingest_indeterminate`、`batch_ingest_timeout` |
| `BatchIngestError` | `PayloadTooLarge`、`PipelineNotFound`、`PipelineTypeMismatch`、`Serialization`、`NotRegistered`（均为 `Settled`） | 413、500、500、500、500 | `batch_ingest_too_large`、`batch_ingest_not_found`、`batch_ingest_mismatch`、`encode_failed`、`state_not_registered` |
| `DeviceError` | `InvalidRules`、`DigestMismatch`、`RulesIo`、`UpdateFailed` | 422、502、500、500 | `device_invalid_rules`、`device_digest_mismatch`、`device_rules_failed`、`device_update_failed` |
| `MeshError` | `NotRegistered`、`NotStarted` / `PeerOffline` / `PeerDraining` / `Overloaded`、`AuthFailed`、`PeerNotAllowed`、`InstanceIdConflict`、`DuplicateDirection`、`FrameTooLarge`、`Config` / `Encode`（均为 `NotExecuted`） | 转为 `AppErr` 后均为 503 | `mesh_not_registered`、`mesh_not_started`、`mesh_peer_unavailable`、`mesh_peer_draining`、`mesh_busy`、`mesh_auth_failed`、`mesh_peer_forbidden`、`mesh_instance_id_conflict`、`mesh_direction_conflict`、`mesh_frame_too_large`、`mesh_config_rejected`、`mesh_encode_failed` |
| `MeshError` | `Timeout` / `Cancelled`、`ConnectionLost`（请求已发出但结局未知，均为 `Indeterminate`） | 504、502 | `mesh_timeout`、`mesh_cancelled`、`mesh_connection_lost` |
| `MeshError` | `Remote`、`MethodNotFound`、`Decode` / `StreamClosed` / `Protocol`（均为 `Settled`） | 透传、404、502 | `mesh_remote_failed`、`mesh_method_not_found`、`mesh_decode_failed`、`mesh_stream_closed`、`mesh_protocol_failed` |
| `MailError` | `AttachmentUnavailable`、`DeadlineExceeded`、`Unavailable`、`Transient`（均为 `NotExecuted`） | 503 | `mail_attachment_unavailable`、`mail_deadline_exceeded`、`mail_unavailable` |
| `MailError` | `Timeout`、`Interrupted`（发信在途超时或中断，均为 `Indeterminate`） | 504、502 | `mail_timeout`、`mail_interrupted` |
| `MailError` | `InvalidRequest`、`AttachmentNotFound`、`AttachmentFailed`、`TemplateFailed`、`Rejected`（均为 `Settled`） | 400、404、500、500、502 | `mail_invalid_request`、`mail_attachment_not_found`、`mail_attachment_failed`、`mail_template_failed`、`mail_rejected` |
| `RollupError` | `CutoffNotPublished`、`Unavailable`、`Busy`（均为 `NotExecuted`；事实流未发布时附 `Retry-After: 60`） | 503 | `database_unavailable`、`database_busy` |
| `RollupError` | `InvalidRequest`、`NotFound`、`StaleVersion`、`UnmarkedSourceWrite`、`Storage`、`NotRegistered`（`rollups check` 漂移报 409） | 400、404、409、409、500、500 | `invalid_rollup_request`、`not_found`、`database_stale`、`database_violation`、`database_mismatch`、`database_failed`、`state_not_registered` |
| `SpreadsheetError` | `SyncLimitExceeded`、`UnsupportedFormat`、`FormatMismatch`、`ZipBomb`、`TooManyColumns`、`TooManyRows`、`ExportLimitExceeded` | 413、422、422 | `file_too_large`、`invalid_format`、`invalid_limit` |
| `SpreadsheetError` | `EmptyHeader`、`BlankHeaderColumn`、`DuplicateHeaderColumn`、`MissingRequiredHeaders`、`InvalidUtf8`、`MalformedCsv`、`WorkbookRead`、`RowMapping`、`InvalidInput` | 422 | `spreadsheet_invalid` |
| `SpreadsheetError` | `Storage`、`WorkbookWrite`、`Database`、`Task`、`Notification`、`Io` | 503、500 | `object_store_unavailable`、`encode_failed`、`database_failed`、`task_failed`、`notify_failed`、`app_error` |
| `JsonRpcClientError` | `Transport`（透传 `HttpClientError`）、`HttpStatus`（非 2xx 状态码与结构化错误体）、`Remote`、`Serialize`、`Deserialize`、`Protocol` | 透传、透传、502、500、502、502 | 透传、透传、`rpc_rejected`、`app_error`、`rpc_invalid` |

`McpPlugin` 治理模式下，`execute_tools` 遇到非法调用返回 `rpc_invalid`，对未标注 `dry_run` 的接口请求演练时在对应结果项返回 `rpc_dry_run_unsupported`；受限模式下单请求超时返回 `rpc_timeout`，响应体超限返回 `rpc_too_large`。

`AuthSyncHub` 处理 Mesh 流式清单注册或状态查询调用时，若 `app_slug` 与已认证对端 `caller.peer_slug` 不一致，返回 403 与 `mesh_manifest_peer_mismatch`；流首帧摘要与清单正文实际摘要不一致时，返回 400 与 `mesh_manifest_digest_mismatch`。

#### 请求流水线、安全拦截与多节点分裂预检

HTTP 请求在进入业务路由前穿过固定顺序的封存流水线，探针端点走独立旁路：

```mermaid
flowchart LR
    in["HTTP 入站请求"] --> br{"路径分流"}
    br -->|"/healthz /readyz /metrics 及独立运维端口"| ops["operations / scrape 信号量（4 KiB / 5s 保护，免鉴权）"]
    br -->|"公网业务与 WebSocket 路由"| maint["Maintenance（维护期回 503 maintenance）"]
    maint --> err["ErrorPages"] --> sec["Security"] --> sess["Session"] --> auth["Authentication"] --> authz["Authorization"] --> hooks["ApplicationHooks"] --> route["Router / Handler"]
```

- **单槽位封存与上下文传递**：`ErrorPages` 到 `Authorization` 五个阶段每阶段至多注册一个提供者，ready 期封存后热路径零锁；`RequestContext` 以共享 `Arc` 贯穿全程，跨进程任务身份使用只允许在 Task/Resident 解码的 `TaskIdentity`（`identity.for_task()`）。

`SecurityPlugin` 各防线的判定合同如下（完整配置见 [`crates/plugins/docs/SECURITY.md`](../../crates/plugins/docs/SECURITY.md)）：

| 安全检查条件 | 拦截响应与行为 | 计入指标 |
|---|---|---|
| 请求体超出 `security.max_body_bytes`（默认 2 MiB） | 返回 413，同步设为原生 HTTP `BodyLimit` | `kxed_security_reject_total{reason="body_limit"}` |
| 来源键超出全局或最长路径前缀分档速率 | 返回 429 附 `Retry-After`（`memory` 按单实例计，`redis` 全集群共享计数） | `{reason="rate_limit"}` |
| Redis 限流超时报错（`on_backend_failure = "local"`，默认） | 退回本进程内同额度限流继续服务（连续 3 次失败后短路 5s 并单飞试探恢复），60s 抑制告警；业务防爆破 `RateLimiter` 保持 fail-closed | `kxed_security_rate_backend_fallback_total` |
| Redis 限流超时报错（`on_backend_failure = "reject"`），或本地主表与网段溢出表（IPv4 `/24`、IPv6 `/48`）均满 | fail-closed 返回 503 附 `Retry-After: 1` | `{reason="rate_backend"}` |
| `trusted_proxy.policy` 为 `unset`（默认）或 `peer` | 取直连对端 IP 限流；若请求携带 `X-Forwarded-For` / `X-Real-IP` / `Forwarded` 则计数并每 60s 限频写 warn | `kxed_security_forwarded_header_ignore_total` |
| `trusted_proxy.policy = forwarded_headers` | 按 `cidrs` 从右向左剥离可信代理取首个外部 IP 写入 `ClientIp`；转发头总长超 2048 字节或格式非法直接回 503 | `{reason="forwarded_header"}` |
| `trusted_proxy.cidrs` 配置矛盾、格式非法或超 64 项；或公网监听未显式设 `policy` | `config check` 与启动直接失败（报错仅含下标不回显原值） | 无 |
| 非安全方法触发无状态 CSRF（`Sec-Fetch-Site` / `Origin` 跨站且不在白名单，或均缺但带 `Cookie`） | 返回 403（无 `Origin` 且不带 `Cookie` 的纯 API 请求放行） | `{reason="csrf"}` |
| WebSocket 升级缺 `Origin` 或跨源不在白名单（按 `Origin` 与 `Host` 主机端口比对） | 返回 403 | `{reason="websocket_origin"}` |
| `security.trusted_hosts` 非空且请求主机名不匹配、缺 `Host` 或带多个 `Host` 头 | 最先判定并返回 400 `http_host_denied`（配置超 64 项或格式非法在启动期拦截） | `{reason="host"}` |
| `security.trusted_proxy.origin_secret_header` 与 `origin_secret` 成对配置但入站请求缺失、多值或不匹配 | 返回 403 `http_origin_verification_failed`（常量时间比对，不消耗限流额度，自动标记敏感头） | `{reason="origin_secret"}` |

多进程部署（Fabric 集群、显式 `server.multi_process = true` 或拆分 `web`/`worker` 角色）下，框架通过 `ProcessTopology` 自动拦截误用单机内存存储导致的跨进程状态分裂（完整 13 项本地数据面与共享方案见[进程内数据的判定](../how-to/SCALING.md#进程内数据的判定)）：

| 进程内存储面 | 启动时处于多进程拓扑 | 运行期动态加入 Fabric 集群 | `fabric.allow_process_local` 承认名 |
|---|---|---|---|
| Cache 内存后端 | 启动失败 | 写 warn，`kxed_cache_degraded = 1` | `cache` |
| Session 内存后端或内存 SQLite | 启动或构建失败 | 写 warn，`kxed_session_store_degraded = 1` | `session` |
| 限流器内存后端 | 启动失败 | 写 warn，`kxed_security_rate_limit_process_local_clustered = 1`（承认后仍为 1） | `rate_limit` |
| Task 存储为内存 SQLite 或相对路径 SQLite 文件 | `build` 阶段拒绝启动 | 写 warn，`kxed_task_storage_degraded = 1`（不摘 `/readyz`） | `task_storage` |
| Search `engine = memory` | 启动失败 | 写告警日志 | `search` |
| Auth / OAuthProvider 内存存储或内存 SQLite | 启动失败 | 写 warn | `auth` |
| Identity 内存存储 | 启动失败 | 写 warn | `identity` |
| ObjectStore `memory()` 或本地目录 `local.root` | `build` 阶段拒绝启动 | 写 warn | `object_store` |
| ReliablePush `backend = "memory"` 或内存 SQLite | `build` 阶段拒绝启动 | 写 warn | `reliable_push` |
| Ledger `backend = "memory"` 或 `"wal"` | `build` 阶段拒绝启动 | 写 warn | `ledger` |
| StateMachine `backend = "memory"` | 启动失败 | 写 warn | `state_machine` |
| BatchIngest `backend = "memory"` | 启动失败 | 写 warn | `batch_ingest` |
| DomainEvents 内存存储 | 启动失败 | 写 warn | `domain_events` |
| Livecell `UploadHandler` 声明 `ProcessLocal` | 启动失败 | 写日志，`kxed_livecell_upload_store_degraded = 1` | 无承认名，必须改用共享存储 |

解决状态分裂只有两条路径：**切换为 Redis / 共享 SQL / S3 等集群共享后端**（推荐，各节点状态严格一致），或将上表承认名显式写入 `fabric.allow_process_local`（仅消除启动报错与告警，缓存摊薄、会话丢失与限流翻倍的物理后果不变）。

#### 统一持久化存储契约与动态表名规范

各模块通过公开的存储接口接入自定义后端。使用默认 SQL 后端时，可用 `.with_table_prefix(prefix)` 统一设置前缀，或用 `.with_tables(tables)` 覆盖单张表名。各模块的入口见下表。

`kxed_core::database` 校验表名与派生索引名。表名须匹配 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`，同一组件忽略 ASCII 大小写后不得重名。名称上限为 63 字节（`MAX_TABLE_NAME_LEN`）。校验失败返回 `TableNameError` 或模块的 `*TablesError`。

| 模块 | Store Trait | 默认 SQL 实现 | 动态表名配置 | 插件/入口配置方式 |
| --- | --- | --- | --- | --- |
| `task` | `TaskStore`（`CronStore` + `GraphStore` + `DeadLetterStore`） | `SqlTaskStore` | `TaskTables` | `.with_table_prefix` / `.with_tables` |
| `ledger` | `LedgerStore` | `SqlLedgerStore` | `LedgerTables` | `LedgerPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `session` | `SessionBackend` | `SqlSessionStore` | `SessionTables` | `SessionPlugin::backend` / `.with_table_prefix` / `.with_tables` |
| `state_machine` | `StateMachineStore` | `SqlStateMachineStore` | `StateMachineTables` | `StateMachinePlugin::adapter(store)` 使用自定义存储，需移除 `state_machine.backend`。内置 SQL 存储用 `.with_table_prefix` / `.with_tables` |
| `domain_events` | `DomainEventStore` | `SqlDomainEventStore` | `DomainEventTables` | `DomainEventsPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `auth`（有状态会话与 Cedar 授权） | `AuthStore`、`EntityStore` | `SqlAuthStore`、`SqlEntityStore` | `AuthTables`、`AuthzTables` | `AuthPlugin::with_store` / `.with_entity_store` / `.with_table_prefix` / `.with_auth_tables` / `.with_authz_tables` |
| `auth::oauth` | `OAuthIdentityStore` | `SqlOAuthIdentityStore` | `OAuthTables` | `AuthPlugin::with_oauth_store` / `.with_table_prefix`（共用） / `.with_oauth_tables`（单独指定） |
| `reliable_push` | `ReliablePush` | `SqlPush` | `ReliablePushTables` | `ReliablePushPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `webhook` | `WebhookOutboxStore` | `SqlWebhookOutboxStore` | `WebhookTables` | `WebhookPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `seaorm::audit` | `AuditLogStore` | `SqlAuditLogStore` | `AuditTables` | `AppState` / `FlyDatabaseAccountPlugin` / `SqlAuthzAuditSink` 注入自定义 `AuditLogStore` 或 `AuditTables` |
| `settings & flags` | `SettingsStore`、`FeatureFlagStore` | `SqlSettingsStore`、`SqlFeatureFlagStore` | `SettingsTables` | `SettingsPlugin::with_settings_store` / `.with_feature_store` / `.with_table_prefix` / `.with_tables` |
| `notify` | `NotifyStoreBackend` | `SqlNotifyStore` | `NotifyTables` | `NotifyPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `cache` | `CacheBackend` | `SqlCacheStore`（别名 `SqlCacheBackend`） | `CacheTables` | `CachePlugin::with_backend` / `.with_table_prefix` / `.with_tables` |
| `rollups` | `RollupLedgerStore` | `RollupStore` | `RollupTables` | `RollupsPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `search::sync` | `SearchSyncStore` | `SqlSearchSyncStore` | `SearchSyncTables` | `SearchPlugin::with_sync_store` / `.with_table_prefix` / `.with_sync_tables` |
| `i18n::db` | `TranslationStore` | `SqlTranslationStore` | `I18nTables` | `I18nPlugin::with_translation_store` / `.with_table_prefix` / `.with_tables` |

建表迁移直接创建当前结构，不补旧列或清理旧索引。默认表名不变。覆盖表名后，索引和触发器名称随物理表名派生。

#### 测试套件（`testing` feature）

开启 `testing` feature 后，门面公开插件级 `PluginHarness`、当前线程日志捕获 `CapturedLogs`、恶意跳转测试集 `HOSTILE_RETURN_PATHS` 与全栈 `TestApp`：

- **测试配置**　`TestApp::start(app)` 默认使用 `kxed::testing::config()`，隔离本地配置文件和环境变量，监听端口设为 `127.0.0.1:0`。仅启用 `task-sqlite` 时，测试配置才把任务库的默认文件改成内存 SQLite。需复用配置目录时用 `ephemeral(loader)`。
- **HTTP 客户端与链式断言**：支持 `get`/`post`/`put`/`patch`/`delete` 及 `*_json`，提供匿名 `client()`、自动签发真实令牌的 `acting_as*` 与自动维护 Cookie 和同源 `Origin` 的 `session_client()`。`TestResponse` 内置 `assert_status`、`assert_json`、`assert_json_path`、`assert_error_code`、`assert_header`、`assert_see`、`assert_dont_see` 与 `assert_redirect`。
- **异步副作用核验与逻辑时钟 `TestClock`**：内置 `submissions::<T>()`、`drain_tasks()`、`perform(task)`、`broadcasts::<E>(topic)`、`pushes::<E>(uid)`、`wait_until` 以及统一的 `assert_submitted*` / `assert_emitted*` / `assert_broadcast*` / `assert_pushed*` 断言族。`app.clock()` 控制签名、身份、数据库会话、进程内限流与延迟 Task 到期时刻（租约与外部 Redis TTL 仍走物理时间，持久 Cron 调 `sync_cron_clock()` 同步游标）。
- `FlyAccounts` 和 `FlyAdmin` 返回带状态码的 `AppErr`。`admin_of(&viewer).await?` 校验身份和凭据范围，并绑定审计操作者。应用须在写入前检查业务权限。命令与种子脚本可通过 `admin()?` 获取不绑定登录者的管理接口。

## 4. 入站执行模型

普通入站流量遵循「落在哪台进程，就在哪台进程执行」的直通原则，框架绝不在后台悄悄把普通 HTTP 请求或长连接代理改写为跨节点远程调用：

```mermaid
flowchart LR
    client["客户端"] --> proxy["反向代理 / 负载均衡"] --> process["kxed 进程"] --> handler["本机 Handler"] --> response["直接写回响应"]
    handler --> work["按需发起 Task / dispatch / Event / Resident"]
    handler --> push["按需调用 push / broadcast"]
```

- **连接与数据报本地归属**：HTTP 请求在收包进程直接生成响应；WebSocket 与业务 TCP 连接终生固定在接受握手的进程（节点退出由客户端重连）；单个 UDP 数据报仅在收包进程触发一次 handler。未调用 `App::tcp` 或 `App::udp` 登记的名字不会绑定端口。
- **强制要求 `panic = "unwind"`**：所有协议与后台 handler 的故障隔离均建立在 `catch_unwind` 之上（HTTP panic 回 500、计 `kxed_handler_panic_total` 并上报脱敏 `ErrorOrigin::Panic`，当前连接继续服务）。严禁在 Cargo profile 设置 `panic = "abort"`，否则单次 panic 会直接击穿整个进程（以此编译的二进制启动时会打印 `kxed::runtime` warn）。

### 4.1 procedure：query、mutation 与 subscription

`#[query]`、`#[mutation]` 与 `#[subscription]` 统称 Procedure。同一声明可供进程内调用、浏览器 `/_rpc`、REST 和 Livecell 使用。gRPC 与 MCP 需注册对应插件，桌面 IPC 需宿主提供桥接。

- **防旁路单元类型封装**：过程宏将原 `async fn` 转换为同名单元结构体，函数体封闭在私有常量块内，杜绝业务代码绕过鉴权与校验流水线直接裸调函数（注意避免局部变量或闭包参数与 procedure 重名，见 [procedure 教程](../guide/02-procedures.md#同名的局部变量与参数)）。
- **复用标准派生宏**：输入要求 `Serialize + DeserializeOwned + Validate + ToSchema`（中文字符长度校验需写 `#[garde(length(chars, ..))]`），输出与流元素要求 `Serialize + DeserializeOwned + ToSchema`，返回 `Result<O, AppErr>`（流式返回 `Result<Streamed<T>, AppErr>`）。

[Procedure 参考](PROCEDURE.md) 列出宏属性、八步检查和状态码。[流式调用教程](../guide/17-procedure-streams.md) 演示订阅和重连。

传输层通过 `procedure::Session::open(ctx, origin, credential, capabilities)` 对接流水线，内置 `HTTP`、`TAURI`、`LIVECELL`、`WS`、`TCP`、`UDP` 六档传输能力矩阵，不满足调用要求时统一返回 400 `procedure_not_supported_on_transport`。进程内直接调 `ctx.call` 的标准写法如下：

```rust,no_run
use kxed::plugins::seaorm::{AppCtxList, Found, ListSpec};
use kxed::prelude::*;

mod note {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};
    use kxed::plugins::seaorm::RouteBinding;
    use kxed::prelude::{utoipa, ToSchema};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, serde::Deserialize, ToSchema)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl RouteBinding for Entity {}
}

const NOTE_LIST: ListSpec = ListSpec::new().sort(&["id", "title"]).search(&["title"]);

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct Rename {
    #[garde(length(chars, min = 1, max = 64))]
    pub title: String,
}

/// 进程内调用：沿用调用方身份，对方的 permission、`can` 与校验照常执行，不扣限流。
#[mutation(permission = "note.write", can = "update")]
async fn rename_note(
    ctx: &AppCtx,
    note: Found<note::Entity>,
    input: Rename,
) -> Result<String, AppErr> {
    Ok(input.title)
}

#[query(permission = "note.view")]
async fn notes(ctx: &AppCtx, input: ListInput) -> Result<Collection<note::Model>, AppErr> {
    ctx.list::<note::Entity>(&input, &NOTE_LIST).await
}
```

调用参数约定：仅含 `Found<E>` 时传 `Id<K>`，同时含输入结构体时传 `WithId::new(id, input)`（JSON 线上平铺为同一对象），无参传 `()`。在后台 Task/Cron/Event 中调用 `internal` 接口写 `ctx.system().call(..)`（多租户实体链式加 `.for_tenant(tenant)`，缺失回 403 `tenant_required`；代特定用户执行写 `.on_behalf_of(&identity)`）。

#### 执行位置

非流式 query 与 mutation 可通过宏属性指定跨进程执行位置（与 `public` 及 `Streamed<T>` 互斥，query 禁写 `task`）：

| 位置属性 | 实际执行节点 | 调用方拿到的返回值 |
|---|---|---|
| 缺省 | 收到请求的当前进程 | 业务结果值 `O` |
| `dispatch` | 集群内负载最低的有资格执行节点（wire 名 `procedure.<name>`） | 业务结果值（query 对未知错误最多重发 3 次，mutation 不自动重发） |
| `task` / `task(queue = "..", ..)` | 持久队列 Task worker（任务名 `procedure.<name>`） | 签名令牌 `TaskRef<R>`（JSON 为 `{"task": "<签名串>"}`） |
| `resident(Room, key = "room")` | 承载 `<租户或 guard>:<input.room>` 的唯一 Resident 节点 | 业务结果值（函数签名为 `(ctx, state: &mut Room, input)`） |

跨进程委托的安全重检规则：接收节点先完成全套入口校验，随后将发起人 `TaskIdentity` 与凭据有效期封入载荷；实际执行节点在跑函数体前**重新核验**发起人的角色、权限、`Found` 与 `can`（排队期间被封禁或撤权的账号在执行刻立即拦截，超过凭据有效期返回 401 `authentication_stale`）。`task` 位置返回的 `TaskRef` 需要配置 `app.key` 签名，配套内建 `task.status` 与 `task.cancel` 接口（越权、伪造或不存在统一返回防枚举 404）。

### 4.2 对外传输 `/_rpc`

存在对外 procedure 时，内置 `ProcedurePlugin`（API 版本由 `App::api_version(n)` 指定，默认 `1`）自动挂载以下 HTTP 与 WebSocket 端点：

| 挂载端点 | 协议行为与载荷格式 |
|---|---|
| `POST /_rpc/{name}` | 接收 `application/json` 请求体，成功返回 200 JSON 结果（`()` 返回 `null`），失败返回标准 `AppErr` 状态码与 JSON |
| `<METHOD> <path>`（REST 投影） | 声明了 HTTP 方法路径时同步挂载：`GET` / 无体 `DELETE` 解析查询串并与路径参数合并，其余方法合并 JSON 体与路径参数（路径参数优先） |
| `GET /_rpc/_describe` | 登录可见的完整契约元数据（含规范化 schema、幂等性、限流额度、错误码字典与 `api_version`，隐藏内部 `role` / `permission` / `can` 策略名） |
| `GET /_rpc/_client.js` | 同版本内嵌浏览器客户端脚本 `$kxed.rpc` |
| `GET /_rpc/ws` | 单连接多路复用通道：按客户端 `corr` 并发承载 `call`、`cancel`、`auth` 上行帧与 `item`、`error`、`done`、`open` 下行帧（支持子协议或首帧 Bearer 认证）。`call` 带 `ack_open: true` 时，流通过准入、开始推送前回 `{"corr":n,"kind":"open","procedure_kind":"query\|mutation\|subscription"}`，一元结果和被拒的调用不发，不带 `ack_open` 的客户端行为不变 |

HTTP 流式响应使用 `text/event-stream` 并带 `X-Kxed-Kind` 头。建立流之前的错误返回普通 JSON。

| 情况 | 行为 |
| --- | --- |
| 断点续订 | `delivery = "reliable"` 为发布事件分配递增的 `seq`。有主题代际 `epoch` 时，SSE 的 `id` 与续订头 `Last-Event-ID` 都用 `<epoch>:<seq>`，WebSocket 续订带 `resume_epoch` 和 `resume_from`。未提供代际时只传序号。`ReliablePushPlugin` 先补发再推送实时数据 |
| 落后超过保留上限 | 流以 503 `topic_lagged` 结束。客户端重新拉取快照 |
| 客户端断开 | 三种流共用相同的缓冲上限（`STREAM_BUFFER` 为 16）。query 和 subscription 立即停止，mutation 在两次 `yield` 之间停止 |
| 身份复查 | `GuardedStream` 每秒检查一次。身份失效返回 401 `authentication_expired`，连续 3 次读存储失败返回 503 `authentication_unavailable`，停机返回 503 `unavailable` |
| 权限和记录可见性 | query 和 subscription 每 15 秒（`AUTHZ_RECHECK_EVERY`）合并复查。撤权返回 403 `forbidden` 或 404 `not_found` |

以下请求在进入业务函数前被拒绝。

| 违规情形 | 状态码 | 机器码 `code` |
|---|---|---|
| Cookie 会话写请求跨站且 `Origin` 不在 CORS 白名单（跨源 SPA 请用 Bearer 令牌） | 403 | `rpc_cross_site_denied` |
| Cookie 请求漏传 `Content-Type`，或请求的 `Content-Type` 不是 `application/json` | 415 | `unsupported_media_type` |
| `Idempotency-Key` 为空或含不可见非 ASCII 字符 | 400 | `task_invalid_idempotency_key` |
| 可靠 SSE 订阅的 `Last-Event-ID` 格式错误。序号须为非负整数，可选的代际只能含 1 至 64 个英文字母、数字、连字符或下划线 | 400 | `invalid_last_event_id` |
| 客户端显式版本低于服务端 `rpc.min_api_version` | 426 | `rpc_upgrade_required` |
| `/_rpc/ws` 上行帧类型未知或 JSON 结构损坏 | 400 | `rpc_invalid_frame` |

最低版本检查读取请求头 `X-Kxed-Api` 或 WebSocket、TCP 调用帧的 `api_version`。JSON-RPC 使用错误码 `-32026`，gRPC 使用 `FAILED_PRECONDITION`，MCP 工具调用返回 HTTP 426。未提供版本的客户端保持兼容。

- **直传签发、CLI 诊断与客户端代码生成**：内建 `upload.begin` 对超 `livecell.uploads.direct_max_bytes` 回 400 `rpc_upload_rejected`、后端不支持预签名回 501 `rpc_upload_unsupported`。命令行提供 `./app rpc describe`、`rpc list`、`rpc plan` 与生成强类型前端 SDK 的 `./app rpc ts`（feature `rpc-ts`）；启动期自动对可能丢失 JS `number` 精度的无界 `int64` 字段打印 warn，并拦截同名异构的 schema 类型冲突。

### 4.3 放置：本机执行与转发远程

桌面混合应用或边缘节点可以把部分 procedure 留在本机执行，其余请求转发给远端服务。把以下两项写在 `config/rpc.toml` 顶层。

```toml
# config/rpc.toml
remote = "https://api.example.com"   # 不写表示纯本机运行
local  = ["fs.", "device."]          # 配了 remote 时仍留在本机执行的名字前缀
```

开启 `procedure-client` 后，`ctx.call` 与 `/_rpc` 使用同一套路由规则。

1. 命中 `rpc.local` 前缀或标有 `internal` 的接口在本机执行。
2. 其余请求由 `RpcRouter` 转发至远端，携带它保管的 Bearer 令牌和 `X-Kxed-Api`。本地 WebView 的 Cookie 不会作为远端身份。

桌面应用可以在 IPC 桥接层复用 `RpcRouter`。转发 SSE 响应时，`RpcRouter` 收齐一帧再解码 UTF-8，只忽略流开头的一次 BOM。行尾可以是 CR、LF 或 CRLF。空行结束一帧，跨数据块的 CRLF 仍算一次换行。普通流不添加序号，可靠事件保留上游给出的 `seq` 与 `epoch`。元素缺少 `payload` 或编码损坏时，流以 `rpc_remote_mismatch` 结束。显式 JSON `null` 是合法元素。

通过内置 `rpc.remote` 续订可靠事件时，SSE 和 WebSocket 的游标都由 `RpcRouter` 写进发往上游的 `Last-Event-ID`。上游负责校验代际、生成快照、补发断线期间的消息并继续推送。即使本机也有同名主题，转发端也不会再合并本机消息。自定义 `RemoteProcedures` 的调用接口不变。

| 异常情形 | 框架处置结果 |
|---|---|
| 只配 `rpc.local` 未配 `rpc.remote`，或远端地址非 `http(s)://` | 配置错误，`config check` 与启动均直接拦截 |
| 某条 `rpc.local` 前缀未命中任何已注册对外 procedure | 启动与 `./app rpc plan` 失败，错误消息以 `rpc_placement_conflict:` 开头并列出悬空前缀 |
| 配了 `rpc.remote` 却未编译 `procedure-client` feature | 启动失败 |
| 桌面端首次登录后核对远端 `_describe` 发现本机前缀与远端重名，或某名字两边都无 | 登录失败，返回 500 `rpc_placement_conflict` |
| 远端网络不可达 | 立即返回 503 `unavailable`（`reason = "offline"`），不离线排队、不自动重发 mutation |
| 远端返回结构与本机声明的输出类型不兼容 | 返回 502 `rpc_remote_mismatch` |

## 5. HTTP 和 WebSocket

### 5.1 HTTP

HTTP 路由层基于原生 HTTP 路由与中间件构建，在保留完整组合灵活性的同时补齐结构化校验与安全边界：

- **路由与分组方法**：`Router` 提供 `route`、`get`/`post`/`put`/`patch`/`delete`/`any`、`group`、`layer`、`ws`、`ws_with_protocols`、`fallback` 及与原生底层路由互转的 `from_http`、`into_http`、`map_http`、`merge_http`、`nest_http`。
- **`layer` 作用域规则**：无论写在顶层、分组还是单条 `MethodRoute` 上，`layer` 都包裹该范围的全部 HTTP 路由（外层先执行、同层按书写顺序执行，统一按 `route_layer` 生效，未匹配路径与 `fallback` 不经过它）。写了 `layer` 的同一层禁止混放 WebSocket 路由，也禁止在无 HTTP 路由的空层写 `layer`（需全局中间件与 WS 共存时，将 HTTP 路由与 `layer` 放进 `group("", ..)`）。
- **提取器与状态注入**：prelude 导出的 `Json`、`Form`、`Query`、`Path` 等提取器在解析失败时统一返回带机器码的 JSON（而非纯文本报错）；`AppCtx` 必须写在消费请求体的提取器之前，业务单例统一用 `App::provide` 注入、`ctx.require_state::<T>()?` 读取。

#### 业务上下文

全框架各执行面的上下文均实现 `AsRef<AppCtx>`，引入 `kxed::prelude::*` 后共享一致的读写与出站调用体验：

| 上下文类型 | 出现位置 | 是否携带请求身份 |
|---|---|---|
| `AppCtx` | HTTP 提取器、`#[on]` 与 `#[dispatch]` 首参 | HTTP 请求内携带当前 `RequestContext`；事件与 dispatch 内无请求身份 |
| `Ws`（及 `Socket` 的 `Conn` / `EventCx`） | WebSocket 处理函数参数 | 继承握手请求身份；调 `require_identity().await` 等鉴权方法时自动按周期复查凭据有效性 |
| `Tcp`、`Udp` | 业务 TCP / UDP 处理函数参数 | 无内置身份，由业务自定义协议握手建立并 `bind(uid)` |
| `ResidentCtx` | Resident 的 `activate`、`handle`、`tick`、`deactivate` 参数 | 无请求身份 |
| `TaskCtx`、`MapCtx`、`ReduceCtx` | Task 处理函数与 `#[on(E, durable)]` 首参 | 无请求身份（审计操作者随持久记录自动传递） |
| `Running` | `App::start()` 返回值 | 无请求身份 |

- **读取依赖的两种姿势**：必填依赖调 `ctx.require_state::<T>()?`（未注册时返回 500 `state_not_registered`，响应固定为 `internal error`，日志打印缺失类型与代码行号）；可选依赖调 `ctx.state::<T>()` 返回 `Option<Arc<T>>`。各上下文刻意不实现 `Deref<Target = AppCtx>`，使无请求上下文在编译期就无法误调仅限 HTTP 的固有方法。

#### AppErr 与错误响应

`AppErr` 是全框架统一的业务与协议错误载体，在线上固定序列化为 `application/json` 的 `ErrorBody`：

| 触发条件 | JSON 响应体结构 | 自动附加响应头 |
|---|---|---|
| 任意 `AppErr` | `{"error": code, "message": .., "status": .., "fields": {..}, "violations": [..], "details": {..}, "retry_after": 秒, "failure": {"class": .., "executed": ..}}`（空集合与缺省项自动省略，未设 code 默认为 `app_error`） | 无 |
| 调过 `with_retry_after(d)` | 同上 | `Retry-After`（按秒向上取整，最小 `1`） |
| 未设 `with_retry_after` 且状态码为 `503` | 同上 | `Retry-After: 1` |
| 状态码为 `401` | 同上 | `WWW-Authenticate: Bearer realm="kxed"` |

`fields` 保留同一字段内的消息顺序，`violations` 单独保留规则顺序。还原同一字段的同一条消息时，出现次数取两者的较大值。按字段分组后无法恢复跨字段的添加顺序。

- **内部详情脱敏**：`AppErr::internal(detail)` 以及由 `String`、`&str`、`io::Error`、`ConfigError` 经 `?` 转入的 500 错误，对外响应 message 固定为 `"internal error"`，真实原因仅以每调用点每 10 秒一条的限频写进服务端 `error` 日志。
- **静态错误码登记 `error_code!`**：如 `error_code!(pub ORDER_PAID = "order_paid", 409, "order is already paid")`，可用 `ORDER_PAID.err(msg)` 构造 `AppErr` 并挂入 `#[mutation(errors = [ORDER_PAID])]` 生成强类型前端错误分支。

下表列出常见拒绝原因。登录和存储错误另见[错误速查](ERRORS.md)。

| 拦截场景 | HTTP 状态 | 机器码 `code` | 触发位置或处理方法 |
|---|---|---|---|
| 缺少有效身份、凭据过期或已撤销 | 401 | `unauthorized` | `ctx.require_identity()`、`AuthPlugin`、WebSocket 身份复查 |
| 用户无权执行动作 | 403 | `forbidden` | `ctx.auth().authorize` 或 Procedure 权限检查 |
| 记录不存在或调用者无查看权限 | 404 | `not_found` | `Found<E>` 与 `can` |
| 认证存储连接超时或故障导致无法核验身份 | 503 | `authentication_unavailable` | 各认证入口与 `IdempotencyKeyHeader` |
| 跨进程委托的 procedure 排队到执行时已超过原凭据有效期（`Settled`） | 401 | `authentication_stale` | 执行节点的 procedure 准入 |
| 明文写请求触发 HTTPS 跳转规则 | 400 | `http_https_required` | 改用 HTTPS。明文 GET 和 HEAD 返回 308 |
| 禁止代入目标身份 | 403 | `auth_impersonation_denied` | 检查目标是否为本人、受保护的账户或嵌套代入 |
| 缺少有效的近期认证 | 403 | `auth_password_confirmation_required` | 重新确认密码 |
| 请求的响应格式不可用 | 406 | `not_acceptable` | 检查 `Accept` |
| 路由名不存在或参数不匹配 | 500 | `http_route_not_found` | 核对命名路由及参数 |
| 响应后动作超出上限 | 500 | `http_after_response_exceeded` | 单个请求最多登记 16 个动作 |
| 当前上下文无法登记响应后动作 | 500 | `http_after_response_unsupported` | 在 HTTP 响应生成前登记 |
| 授权服务不可用 | 503 | `authorization_unavailable` | `AuthzError::Unavailable` |
| 请求绕过框架流水线导致缺少 `RequestContext` 或连接地址 | 503 | `request_context_unavailable` | `AppCtx`、`Authenticated<G>`、`ClientIp`、`PeerAddr` |
| 自定义 `Guard::NAME` 违反命名规则 / 重复注入身份 | 500 | `authentication_invalid_guard` / `authentication_internal` | `Authenticated<G>` / `RequestContext::set_identity*` |
| 当前身份无租户归属 / URL 路径租户参数与身份租户不匹配 | 403 | `tenant_required` / `tenant_mismatch` | `CurrentTenant`、`tenant_route`、`kxed::tenant` 读写接口 |
| `tenant_route` 指定的参数名不在路由模板中 | 500 | `tenant_invalid_route` | `tenant_route` |
| 构造 `Identity`、`TenantId` 或审计 `Actor` 传入空值或超长值 | 400 | `invalid_identity` / `invalid_actor` | `Identity::new`、`TenantId::trusted`、`Actor::new`（服务端脏数据请改调 `.map_err(AppErr::invariant)?` 转 500） |
| 请求路径无法规范化，或同时携带冲突的多份认证凭据 | 400 | `invalid_request_path`、`auth_credentials_conflict` | `AuthPlugin` 中间件 |

框架内置 HTTP 提取器解析或校验失败时的响应对照表如下：

| 提取失败情形 | HTTP 状态 | 机器码 `code` |
|---|---|---|
| `Json<T>` 或 `Form<T>` 请求缺少对应的 `Content-Type` 头 | 415 | `unsupported_media_type` |
| JSON、表单、查询串或单路径参数反序列化失败 | 400 | `invalid_json`、`invalid_form`、`invalid_query`、`invalid_path` |
| 路由模板参数个数与 `Path<T>` 不匹配，或多参数路由上 `Found<E>` 未指明 `PARAM` | 500 | `invalid_path`（响应体固定为 `internal error`） |
| `Multipart` 缺少 boundary 或块格式损坏 | 400 | `invalid_multipart` |
| 读取请求体超出体积上限 / 客户端中途断连 | 413 / 400 | `invalid_body` |
| `PageQuery` 或 `CursorQuery` 页码越界、重复传参或游标损坏（附 `parameter`） | 400 | `invalid_page` |
| `Multipart::next_part` 单文件超限 / 字段总数超限 | 413 | `file_too_large` / `too_many_fields` |
| 上传文件头魔数不在白名单，或 `Valid<..>` 字段违反 `garde` 规则 | 422 | `validation_failed`（附 `fields` 与结构化 `violations`） |

#### 框架错误到 AppErr 的映射

底层有界投递拒绝 `Reject` 转为 `AppErr` 的映射表如下：

| `Reject` 变体 | HTTP 状态 | 机器码 `code` | 固定响应 `message` |
|---|---|---|---|
| `Busy` | 503（附 `Retry-After: 1`） | `busy` | `delivery capacity is exhausted` |
| `Closed` | 503（附 `Retry-After: 1`） | `closed` | `delivery path is closed` |
| `PeerDead` | 503（附 `Retry-After: 1`） | `peer_dead` | `target process is unavailable` |
| `NoRoute` | 404 | `no_route` | `no delivery route to the target` |
| `TooLarge` | 413 | `too_large` | `payload exceeds the delivery size limit` |
| `Encode` | 500 | `encode_failed` | `payload could not be encoded` |

`#[dispatch]` 框架层错误 `DispatchError` 的转换与重试分类如下：

| `DispatchError` 变体 | 触发场景 | HTTP 状态 | 机器码 `code` | `FailureClass` |
|---|---|---|---|---|
| `Unavailable` | 目标繁忙、关闭、断连或滚动升级对端暂不认识函数名且候选用尽 | 503 | `dispatch_unavailable` | `NotExecuted` |
| `NoExecutor` | 当前集群无任何开启任务执行门控的节点 | 503 | `dispatch_no_executor` | `NotExecuted` |
| `TooLarge` | 参数信封超过 64 KiB 单帧上限 | 413 | `dispatch_too_large` | `Settled` |
| `Encode` / `Decode` | 调用侧参数编码失败 / 执行侧参数解码失败 | 500 | `dispatch_encode_failed` / `dispatch_decode_failed` | `Settled` |
| `NotRegistered` | 本机未注册该函数（装配缺陷） | 500 | `dispatch_not_registered` | `Settled` |
| `Timeout` | 超过 `dispatch.timeout` 统一期限 | 504 | `dispatch_timeout` | `Indeterminate` |
| `Interrupted` | 请求发出后底层连接断开 | 502 | `dispatch_interrupted` | `Indeterminate` |
| `ReplyUndeliverable` / `ReplyUndecodable` | 应答超 64 KiB 上限 / 两端应答类型不兼容无法解码 | 502 | `dispatch_reply_undeliverable` / `dispatch_reply_undecodable` | `Indeterminate` |
| `ReplyEncode` / `Panic` / `Failed` | 应答序列化报错 / 执行函数 panic / 其他运行异常 | 500 | `dispatch_reply_encode_failed` / `dispatch_panic` / `dispatch_failed` | `Indeterminate` |

副作用保护与 `AppErr` 自带分类规则：

- **提交副作用后禁返 503（`.after_side_effect()`）**：若 handler 已经完成写库或扣款，后续附带动作（如发通知遇 `Reject::Busy`）切勿直接 `?` 透传出 503，否则上游会误判为「完全未执行」而重复发起请求。在该调用后链式加上 `.after_side_effect()?`，即可把 `NotExecuted` 的 503 自动降级为 500 `Indeterminate` 并剥离 `Retry-After`。
- **内部构造器分类**：`AppErr::wiring(detail)` 表示缺插件、缺密钥或不支持的 SQL 回读（如 MySQL 带冲突处理的 `exec_with_returning` 报 `database_backend_unsupported`），固定为未执行的 500 `Settled`；`AppErr::invariant(detail)` 表示库内脏数据违背不变量，固定为可能已执行的 500 `Settled`。
- **事件发布错误 `EmitError`**：`DurableStorageRequired` 与 `TransactionUnsupported` 转为 500 `event_durable_storage_required` / `event_transaction_unsupported`（`Settled`）；自定义存储回退到逐条接纳时，`PartiallyAdmitted` 转为 504 `event_partially_admitted`（`Indeterminate`）。

#### HTTP 请求准入

所有入站 HTTP 请求在最外层通过三组无等待信号量（`try_acquire`）同步准入，满载直接返回无 `x-request-id` 的 503，绝不在进程内积压无界等待队列：

| 信号量通道 | 并发上限 | 保护范围 | 满载行为 |
|---|---|---|---|
| `request` | `server.http.max_in_flight`（默认 `4096`，上限 `65536`） | 全部公网业务 HTTP 请求与 WebSocket 握手请求（permit 随响应体流彻底释放才归还） | 立即返回 503 |
| `operations` | 固定 `64` | `/healthz`、`/readyz`、`/metrics` 及独立运维端口全部请求（停机 drain 期间保持放行） | 立即返回 503 |
| `scrape` | 固定 `48`（与 `operations` 原子同取） | `/metrics`、`/stat`、`/inspect/requests` 等非探针运维请求，确保始终为存活/就绪探针保底留出 16 个槽位 | 立即返回 503 |

#### 运维端口与公网暴露检查

生产环境安全暴露规则如下：

- **独立运维端口 `server.management.bind`**：配置后三个探针路径移至该端口（`server.public.enabled = true` 时同步从业务端口摘除），插件经 `ManagementRoutes` 挂载的调试端点（如 `/inspect/requests`）也仅在该端口暴露。
- [独立 HTTP 监听](HTTP.md#独立-http-监听)只处理各自的路由。它不经过主端口的 `PublicHttpGraphs`，也不承载运维探针。应用负责为独立路由提供鉴权。`TransportPlugin` 负责绑定、端口冲突检查、就绪和排空。用[独立端口教程](../guide/32-jsonrpc-listener.md)核对路径和请求体限制。
- **非回环公网监听四项强制预检**：当公网 HTTP 或 WebSocket 端口绑定在回环地址之外（含 `0.0.0.0` 与 `[::]`）时，启动与 `config check` 强制核验以下四项，缺一即拒绝启动（详见 [`SECURITY.md`](../../SECURITY.md)）：
  1. 已注册 `SecurityPlugin`（或显式设 `server.http.allow_without_security = true`）。
  2. 已配置独立的 `server.management.bind`（无豁免开关）。
  3. 注册 `SecurityPlugin` 时已将 `security.trusted_proxy.policy` 显式设为 `peer` 或 `forwarded_headers`。
  4. 未显式设 `KXED_ENV` 时不能意外命中本地环境覆盖文件（release 构建即便绑回环也执行此项检查）。

#### 停机与 handler 内部等待

`request` 信号量许可覆盖 handler 内部的所有异步等待（数据库取连接、队列满等待、Resident 重试），下游变慢占满在途数时新请求在入口秒返 503；停机时先关信号量停监听，再在 HTTP 排空切片内等待已接纳响应写完，超期强制销毁连接与协程。

#### request id 与 handler 期限

取得准入许可后，框架为每个请求分配 `x-request-id`（入站头满足 `1..=128` 位合法 ASCII 时原样复用，否则生成跨节点唯一的 `<node8>-<gen8>-<seq016x>`）并注入 `http.request` 追踪 span（识别合法的 W3C `traceparent`）。

handler 从准入到产出响应头受 `server.http.handler_timeout`（默认 `30s`，上限 `1h`；读请求体耗时与升级后的长流不计入）保护：

| 超时或错误情形 | 响应行为 | 指标与限频日志 |
|---|---|---|
| 期限内未返回响应头 | 返回纯文本 504 附 `connection: close`（保留已登记的会话轮换 `Set-Cookie`），handler 可能已产生副作用 | `kxed_http_handler_timeout_total`，每 10s 限频一条 warn |
| handler 返回任意 5xx | 原样输出对应 5xx 响应 | `kxed_http_responses_total{class="5xx"}`，按路由每 10s 限频一条脱敏 warn，并触发 `ErrorReporter` |

#### 请求体与连接边界

连接层与请求体缓冲受多级硬上限保护：

- **单次请求体**　主端口使用 `server.http.max_body_bytes`（默认 2 MiB）。独立 HTTP 服务先用代码指定的上限，再查 `server.http.listeners.<name>.max_body_bytes`，都没设置才回落到主端口配置。独立端口可以更大，也可以更小。若路由另有 `security.max_body_bytes` 限制，还要满足该限制。超过上限返回 413，见[独立端口示例](../guide/32-jsonrpc-listener.md)。
- **进程内在途请求体**　`server.http.max_in_flight_body_bytes` 默认取 64 MiB、主端口上限、配置中最大的独立监听上限和 gRPC 消息上限四者的最大值。代码指定的独立服务上限不会自动抬高预算。如果单次上限高于总预算，启动会失败。
- **连接槽与慢速攻击防护**：每个公网 HTTP 监听并发连接上限为 `2 × max_in_flight`（运维端口为 `128`；未分离运维端口时额外预留 16 条仅服务 `/healthz` 与 `/readyz` 的探针连接）：

| 边界触发条件 | 框架处置动作 | 计入指标 |
|---|---|---|
| 监听连接槽已满 | `accept` 后立即关闭套接字，不卡在内核队列 | `kxed_connection_admission_reject_total{protocol="http",reason="busy"}` |
| 30 秒内未读完请求头 / 请求头超 16 KiB | 超时直接断连 / 超长返回 431 并断连 | 无 |
| 读请求体帧间空闲超 `body_idle_timeout` 或总耗时超 `body_timeout` | 停止读取并返回 408 附 `Connection: close` | 无 |
| 累计读入超出单请求上限 `max_body_bytes` | 停止读取并返回 413 附 `Connection: close` | `kxed_http_responses_total{class="4xx"}` |
| 全进程在途请求体耗尽 `max_in_flight_body_bytes` | 返回 503 `http_request_body_budget_exhausted` 附 `Retry-After: 1` 与 `Connection: close` | `kxed_http_responses_total{class="5xx"}` |
| 响应写出持续停滞超过 `write_idle_timeout` | 强制关闭连接，防止慢读客户端永久钉死许可 | `kxed_connection_write_timeout_total{phase="write"}` |
| 服务端提前应答并关连接（RFC 9112 lingering close） | 在进程 256 个收尾槽内花至多 1s / 1 MiB 排空在途残留包再关 socket，防 RST 冲掉客户端响应（满槽跳过） | `kxed_http_linger_connections` / `kxed_http_linger_skip_total` |

#### TLS、HTTP/2 与 HTTP 层可选能力

- **进程内 TLS（`tls` / `tls-ring`）**：通过 `server.tls.*` 为公网 HTTP、独立 WS 与业务 TCP 开启加密（运维端口保持明文），证书按 `reload_interval` 热轮询平滑切换，无效新证书自动保留旧证书并写 warn；`server.tls.key_exchange_policy` 支持 `hybrid_preferred`（默认，在 `tls` 下优先 `X25519MLKEM768` 并保留经典 ECDHE 回退）、`hybrid_only`（仅允许 TLS 1.3 混合后量子密钥交换，`tls-ring` 或 `min_version = "1.2"` 时 fail-closed）与 `classic`，握手结果计入 `kxed_tls_handshakes_total{protocol,version,key_exchange}`。
- **HTTP/2（`http2`）**：仅作用于公网 HTTP 端口（TLS 下走 ALPN，明文 `h2c = true` 仅收 prior knowledge），内置 Rapid Reset 与本地重置帧限流防护（`max_pending_accept_reset_streams = 20`、`max_local_error_reset_streams = 64`）。
- **静态文件、压缩、上传、追踪与校验插件位置**：`static-files` 挂在安全与认证层之内（拒绝符号链接越界，支持强 ETag）；`compression` 包在最外层仅压缩已知长度的可压缩业务响应（排除 SSE 与 gRPC）。

#### 加密与签名

配置 `app.key`（及平滑换钥列表 `app.previous_keys`）后，上下文解锁对称加密、防篡改签名与入站 Webhook 验签：

- `ctx.app_key()?` 和 `ctx.app_keyring()?` 读取主密钥和密钥组。轮换时用 `Crypto::needs_reencrypt` 识别旧密文。
- `ctx.crypto()?` 用 AES-256-GCM 将用途绑定到密文。敏感字段用 `encrypt_secret`、`decrypt_secret`，需要绑定其他上下文时用带 `_with_aad` 的版本。
- `ctx.signer()?` 提供 `sign_url` 和 `sign_token`。`require_signature()` 校验原始请求 URI。
- `cookies.scoped()` 按应用名添加前缀，并保留 `__Host-` 或 `__Secure-` 在最前面。见[密钥管理](../../crates/core/src/crypto/README.md)。
- **出站 Webhook**　从 `kxed::plugins::webhook` 导入 `SignedWebhookOutbox` 和 `WebhookSigner`。启用 `webhook` 后可用 `MemoryWebhookOutboxStore`。启用 `webhook-sql` 和数据库驱动后，用 `webhook_outbox_migrations` 建表并接入 `SqlWebhookOutboxStore`。需要框架的 `HttpWebhookTransport` 时启用 `webhook-http`。签名、重试、凭据轮换和脱敏见[出站签名与入队](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队)。
- **入站 Webhook 统一验签 `VerifiedWebhook<S>`**：按 `S::NAME` 读取 `webhooks.<name>` 密钥，按 `S::SCHEME` 常量时间核验 HMAC-SHA256 签名与 5 分钟防重放时间窗（`WEBHOOK_TOLERANCE`）：

| `WebhookScheme` | 校验请求头 | 签名拼接原文 | 密钥来源 |
|---|---|---|---|
| `kxed`（默认） | `Kxed-Signature: sha256=<hex>`、`Kxed-Timestamp` | `{timestamp}.{body}` | `secret` 原文，缺省由 `app.key` 按用途派生 |
| `stripe` | `Stripe-Signature: t=<ts>,v1=<hex>` | `{t}.{body}` | `secret` 原文（`whsec_...`） |
| `github` | `X-Hub-Signature-256: sha256=<hex>`（无时间戳） | `{body}` | `secret` 原文 |
| `standard_webhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature: v1,<b64>`（兼容 `svix-` 前缀） | `{id}.{timestamp}.{body}` | 剥离 `whsec_` 后解码 base64 |
| `shared_token` | 自定义固定请求头 | 仅常量时间比对头值（不保护请求体与时间戳） | 非空 `secret` 原文 |

- **幂等防重放 `Cache::once(&hook, future)`**：先写 60 秒处理中锁（`WEBHOOK_PROCESSING_TTL`），业务成功后转为保留期（带时间戳格式 10 分钟，无时间戳格式 72 小时），业务失败或取消自动撤锁允许上游重投。调 `App::webhook::<S>()` 可在 `config check` 与启动期提前拦截缺密钥错误（报以 `App::webhook at <位置> failed: webhooks.<name> uses scheme` 开头的诊断）。

加解密与验签错误到 `AppErr` 的映射如下：

| 错误来源 | HTTP 状态 | 机器码 `code` |
|---|---|---|
| URL/令牌签名无效或过期，`VerifiedWebhook` 缺头、验签失败或超出时间窗 | 403 | `signature_invalid` |
| `Crypto` 密文格式损坏、认证标签不符或用途不匹配 | 400 | `decrypt_failed` |
| 待签内容不可签名 / 明文序列化失败 | 500 | `signature_unsignable` / `encrypt_failed` |
| 系统随机数不可用（唯一可重试的 `NotExecuted`） | 503 | `random_unavailable` |
| Webhook 密钥为空或无法解码（不回显密钥原文） | 500 | `webhook_invalid_secret` |
| 未配置 `app.key` 却调用加密/签名，或 Router 未过 `CookieLayer` | 500 | `app_key_missing` / `cookies_unavailable` |

#### gRPC

开启 `grpc` feature 后，应用既可通过 `GrpcRoutes` 挂载标准 `.proto` tonic 服务（方法内调 `kxed::grpc::ctx(&req)?` 取 `AppCtx`、`kxed::grpc::status(err)` 映射错误码），也可挂载 `GrpcProceduresPlugin`（`rpc-grpc`）或 `McpPlugin`（`rpc-mcp`）将对外 procedure 零代码投影为 gRPC / MCP 接口。

一元与长流模式的限额由 `server.http.grpc.streaming` 切换：

| `server.http.grpc.streaming` | 体积与耗时限制 | 超限响应 |
|---|---|---|
| `false`（默认） | 整包受 `max_message_bytes` 约束，受 `handler_timeout` 总时限管辖 | HTTP 413（无 `grpc-status`） |
| `true`（需开 `http2`） | 豁免总包上限与 `handler_timeout`，保留帧间空闲超时并逐帧核验 `max_message_bytes`（默认 4 MiB） | `grpc-status: 8`（RESOURCE_EXHAUSTED） |

#### Server-Sent Events 与长响应

`Sse::new(&ctx, stream)` 自动处理 15s 心跳、停机重连帧（`event: kxed.drain`）与每秒登录态复查（凭据失效下发 `event: kxed.unauthorized` 后断流）。由于 SSE 与流式 gRPC 长期占用请求槽，框架将它们与 WebSocket、业务 TCP 一起纳入全局连接数 `server.connections.max` 与按源配额 `max_per_source`（IPv4 单 IP、IPv6 `/64`，回环网段 `exempt_sources` 默认豁免）：

| 连接配额满载条件 | SSE 响应 | 流式 gRPC 响应 | 计入指标 |
|---|---|---|---|
| 单来源连接数达 `max_per_source` | 429 `source_busy`（附 `Retry-After: 1`） | `grpc-status: 8`（RESOURCE_EXHAUSTED） | `kxed_connection_admission_reject_total{protocol="sse"\|"grpc_stream",reason="source_busy"}` |
| 全局连接数达 `server.connections.max` / 停机准入已关 | 503 `busy` / 503 `closed` | `grpc-status: 14`（UNAVAILABLE） | 同上，`reason="busy" \| "closed"` |

Livecell 内置 SSE 路由收到停机信号后发送 `kxed.drain`（`retry: 1000`）并结束响应。自定义流和直接调用 `sse_response`、`sse_response_with_heartbeat` 的处理函数需自行监听 `ctx.http_drain_signal()?`。

HTTP 排空时间用完后，框架取消剩余连接和 `after_response` 任务，记录警告。仅因该阶段到期而取消，不会导致停机失败。

### 5.2 WebSocket

WebSocket 默认在公网 HTTP 端口升级，也可通过 `server.websocket.bind` 或 `App::ws_bind` 绑定独立端口。连接建立后拥有独立的 `RequestContext`（取消令牌代表连接断开），单条连接仅占用一个 Tokio 协程同时驱动读泵、业务 handler 与批量写协程。

`Ws` 连接句柄提供的核心方法：

- **收发帧**：`recv()` 读取下一帧（对端正常关闭或静默掉线返回 `None`，帧超 64 KiB 或非法 UTF-8 回 400 `Err`）；`send(event)`、`send_bytes`、`send_text` 执行非阻塞有界入队；`send_text_wait(text).await` 最多等待 1 秒腾出配额；`sink()` 克隆跨协程发送面，`close()` 幂等触发 1 秒排空关闭。
- **在线与房间订阅**：`bind(uid)` / `unbind()` 维护 Presence；`join(topic)` / `join_with(topic, meta)` / `leave(topic)` 维护房间成员；`filter_outbound` 在广播入队前按连接动态裁剪消息；`require_identity().await` 按周期复查登录态。

读泵反压、出站公平预算、慢读驱逐与连接配额规则如下：

- **预读 1 帧反压与固定 Ping**：读泵自动应答底层 Ping/Close，但最多预读 1 条数据帧等 `recv()` 取走（不调 `recv()` 会通过 TCP 窗口反压客户端并暂停后续控制帧读取）。服务端按 `min(15s, read_idle_timeout / 4)` 固定发 Ping，超 `read_idle_timeout`（默认 60s）无入站帧则断连并计 `kxed_connection_read_timeout_total`。单帧与重组消息硬上限均为 **65536 字节**（超限以 1009 `message_too_big` 关连接）。
- **连接与全局双层出站预算**：单条 WS/TCP 连接出站上限为 **256 帧与 1 MiB**，全进程所有连接共享 **64 MiB** 出站预算。当全局余量低于 16 MiB（1/4）且某连接已占满 256 KiB（单连接上限 1/4）时，该连接的新 `try_send` 直接返回 `Reject::Busy`，防止大流量连接饿死其他轻载连接。
- **120 秒慢读客户端自动驱逐**：队首帧积压超 120 秒，或连接持续占用 `>= 256 KiB` 达 120 秒仍未排空时，立即判定为慢读对端强制断开并释放配额，计入 `kxed_connection_stall_evict_total`。
- **全局与按源连接准入（WS 与业务 TCP 共用 `server.connections.max`，默认 4096）**：带 `Upgrade: websocket` 的请求在跑认证查库前先做零开销余量快检；全局满回 503（TCP 直接关 socket，计 `reason="busy"`），单来源超 `max_per_source`（默认 `min(256, max)`）回 429（计 `reason="source_busy"`）。

WebSocket 上的强类型 `Event` 固定编码为不超过 65536 字节的 JSON 文本信封（单播为 `{"kind":"TypeName","body":{}}`，房间广播末尾多 `"topic":"orders.42"`，跨节点扇出共享同一份编码缓存零拷贝克隆）：

| 出站校验结果 | 返回行为 |
|---|---|
| 最终 JSON 文本超过 65536 字节 | 返回 `Reject::TooLarge` |
| serde JSON 序列化报错 | 返回 `Reject::Encode` |
| 正常通过 | 多连接共享同一块 `Utf8Bytes` 内存 |

#### 订阅帧

`App::socket(path, Socket::new().relay::<E>("room.{id}"))` 提供免手写循环的 JSON 频道协议：客户端在同一条连接上发送订阅控制帧与业务 relay 事件（带 primary guard 身份的连接在首帧前自动绑定 `<guard>:<subject>`，单连接最多订 256 个 topic）：

| 帧方向 | JSON 帧结构 |
|---|---|
| 客户端 -> 服务端（控制） | `{"type":"subscribe","topic":..,"ref"?:..,"resume"?:true}` 与 `{"type":"unsubscribe","topic":..,"ref"?:..}` |
| 客户端 -> 服务端（转发） | `{"kind":..,"body":..,"topic":..,"ref"?:..}`（向同 topic 其余连接透传，不附带发送方身份） |
| 服务端 -> 客户端（应答） | 带 `ref` 请求必回一帧 `{"type":"reply","ref":..,"ok":true,"lagged"?:true}` 或 `{"ok":false,"status":..,"error":..}`；无 `ref` 失败回 `{"type":"error",..}` |
| 服务端 -> 客户端（推送） | 房间事件带 `topic` 字段，单播 `push` 不带 `topic` 字段 |

上行帧格式错误统一回 400 `bad_frame` 且不断连；业务级拒绝码如下：

| 状态码与 `error` 码 | 触发条件 |
|---|---|
| 400 `bad_body` / 400 `missing_topic` | `body` 无法反序列化为 `E` / 事件帧未传 `topic` |
| 403 `not_subscribed` / 403 `relay_not_allowed` | 当前连接尚未订阅该 topic / topic 不匹配 `relay::<E>` 声明的模式 |
| 404 `unknown_event` | 事件 `kind` 未在当前 `Socket` 注册 |
| 413 `body_too_large` / 500 `reply_too_large` | 上行 `body` 超 4 KiB / 下行成功应答超 64 KiB |
| 429 `rate_limited` / 429 `topic_limit_exceeded` | 超出单连接 10 次/s 或本进程单 topic 50 帧/s 限速 / 订阅数超 256 个 |
| 其他业务错误或 panic | 取 `AppErr::code()`（panic 回 500 `internal`，连接继续存活） |

## 6. 业务 TCP 和业务 UDP

本节列出入站服务的帧、连接和回复限制。主动连接第三方时，见[出站 TCP 和 UDP 客户端](../../crates/kxed/src/protocol/README.md)。连接恢复后，应先核对上一次请求是否已执行。

### 6.1 业务 TCP

业务 TCP 与集群内部 Fabric TCP 使用完全独立的端口与协议：

- **具名监听注册**：调用 `App::tcp(name, TcpService::new(handler))` 注册（名称限 `1..=64` 位 `[a-z0-9_]`，重名或配置未注册名在绑定前报错）。监听地址优先级为 `with_bind_addr(addr)` > `server.tcp.listeners.<name>.bind` > `server.tcp.bind`（默认 `127.0.0.1:9443`）。
- **连接上下文与 RPC 适配器**：`Tcp` 携带同格式 `RequestContext` 并实现 `AsRef<AppCtx>`，提供跨协程发送面 `sink()`。`TcpService::procedures()` 提供基于 CBOR 帧的多路复用 procedure 适配器（首帧 `auth` 携带可选 Bearer，单连接上限 64 个并发调用，支持 `reliable` 断点续订）。
- **两道自动读空闲期限**（仅在调用 `Tcp::recv` 等待对端数据时计时）：

| 超时阶段 | 框架处置动作 | 计入指标 |
|---|---|---|
| 建连后在 `server.tcp.first_frame_timeout`（默认 `10s`）内未收到首帧 | 关闭连接，`recv()` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 后续相邻两帧间隔超过 `server.tcp.read_idle_timeout`（默认 `5m`） | 关闭连接，`recv()` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="read_idle"}` |

默认分帧采用 `u32 little-endian 长度前缀 + payload`（单帧上限 **65536 字节**，允许空帧；出站最多 32 帧合并执行一次零拷贝向量写 vectored-write）：

| `Tcp::recv()` 读取条件 | 返回结果 |
|---|---|
| 对端正常关闭（FIN/RST/超时/不可达）且读缓冲无半截残帧 | `None`（收到 FIN 即进入连接终止，不支持半关闭后继续回包） |
| 对端断开时读缓冲残留不完整半帧 | 400 `Err` |
| 本端底层套接字 I/O 错误 | 500 `Err` |

应用也可调用 `TcpService::with_codec(factory)` 替换为 `kxed::net::codec` 下的 `LinesCodec`、`LengthDelimitedCodec` 等自定义编解码器（`with_max_frame_len` 约束单帧总长，解码后载荷仍不得超过 65536 字节）。

### 6.2 业务 UDP

业务 UDP 与集群成员 gossip UDP 物理隔离：

- **监听与并发上限**：调用 `App::udp(name, UdpService::new(handler))` 注册（默认绑 `127.0.0.1:9444`）。每个入站数据报在本进程触发一次 handler，在途 handler 达 **256 个**时丢弃新包并计 `kxed_udp_drop_total{reason="handler_capacity"}`。
- `UdpService::procedures()` 接收 CBOR 数据报，字段为 `corr`、`name` 和可选的 `input`。无法解码时静默丢弃。匿名调用限于 `public`、`idempotent` 的非流式操作。
- 每个监听按「来源 IP、`corr`、Procedure 名」缓存已生成的应答，最多 4096 条，保留 60 秒。源端口和输入不参与匹配。重复请求可能在前一次调用完成前到达，满容量时新结果也可能不入缓存。业务写入仍须自行去重。
- `Udp::reply` 和 `reply_bytes` 只回给当前数据报的来源。普通处理器按下表限制回复量。Procedure 适配器识别出已注册且非内部的操作时，将该包回复预算至少提高到 256 字节，容纳结构化错误。

| 来源绑定状态 | 出站回复约束 | 计入指标 |
|---|---|---|
| 尚未调用 `bind(uid)`，单包累计回复字节超出入站包长度的 3 倍 | 超限的那次回复同步返回 `Reject::TooLarge` 并不发送 | `kxed_udp_reply_reject_total{reason="amplification"}` |
| 已完成 `bind(uid)` 认证绑定 | 解除 3 倍放大限制 | 无 |

出站队列与 UDP Presence 地址绑定预算如下：

| 资源项 | 硬上限 |
|---|---|
| 出站写队列深度 | `256` |
| 直接 `reply` 字节预算 / 单条 Presence 地址绑定字节预算 | 各 `1 MiB`（共同计入 Runtime 64 MiB 全局出站预算） |
| 单包可移植载荷上限 | `65507` 字节（65508 字节同步返回 `Reject::TooLarge`） |
| 单 Runtime 最大 UDP 绑定数 `server.udp.max_bindings` | 默认 `4096`（范围 `1..=262144`，满载返回 `Reject::Busy` 并计 `kxed_udp_binding_admission_reject_total`） |

同地址重复 `bind` 同一 uid 仅刷新活跃时间戳而不重发集群广播；默认连续 **30 秒**无入站包自动解绑（分 64 个分片定量清理，每轮单分片至多摘除 64 条，锁外执行 Presence 解绑，实现见 [DESIGN 第 8 节](../concepts/DESIGN.md#8-业务-udp-实现)）。

## 7. Task、result dispatch 和 Event

按调用方需要等待的结果选择后台工作方式。

- [Task](../../crates/runtime/docs/TASK.md) 返回可查询和取消的任务句柄。能否跨重启恢复取决于[存储](../../crates/runtime/docs/STORAGE.md)。
- [Result dispatch](../guide/15-dispatch.md) 等待一次函数调用的结果，执行进程可能位于其他节点。
- [Event](../../crates/runtime/docs/EVENT.md) 把通知交给订阅者。发布完成时，持久订阅的业务动作可能还没有执行。

### 批量接纳与执行结果

`ctx.submit_all(tasks)` 接收同类型的任务，按输入顺序返回句柄。一次最多 1000 条，超出返回 `TaskSubmitError::TooLarge`。内置 SQL 存储在一笔事务内接纳，Redis 使用一次脚本。收到 `CommitUnknown(id)` 时，优先按错误中的任务 ID 回查：该 ID 优先取本批首条不带唯一键与幂等键的候选任务号，查到即确认整批已落库；全批均带键时回退为首条候选号，若该条复用存量任务则该号不会落库。查不到记录不等于未执行，结果未知时不得直接重发，须按业务结果核对。显式内存模式逐条接纳，后续失败不会撤销先前已接纳的任务。

直接发布持久事件也会尝试整批提交各订阅的投递记录。自定义 `TaskStore` 返回 `UnsupportedBackend` 时，发布路径才改为逐条并发提交。部分成功后，应保留原发布键和已经接纳的订阅信息。业务写入需要和投递一起提交时，使用[同库事务](../guide/12-events.md#与业务写入同提交)。

### 7.8 Result dispatch

`#[dispatch]` 将异步函数包装为可跨节点负载均衡执行的 RPC，选路综合比较各执行节点的 Task 与 dispatch 在途负载并立即预占名额（同负载优先本机）：

- **单机与多机严格同构校验**：参数与 `Result<T, E>` 应答用 CBOR 编码，外层信封用 postcard，各自上限均为 **64 KiB**。本机调用虽不走 TCP，但对含自定义 serde 或 `#[serde(skip)]` 的复杂类型照常跑一轮内存编解码往返（纯基础类型直算精确长度省分配），确保 N=1 与 N>1 得到分毫不差的值与边界错误：
  - 请求信封超 64 KiB：函数不执行，返回 413 `dispatch_too_large`。
  - 应答超 64 KiB / 应答无法解码：函数**已经执行**，分别返回 502 `dispatch_reply_undeliverable` 与 502 `dispatch_reply_undecodable`，调用方切勿当作未执行盲目重试。
  - 参数序列化报错：返回 500 `dispatch_encode_failed` 并写 warn。
- **审计操作者透传与期限截断**：信封自动携带当前 `current_actor()`（无上下文为 `system`，见 [`AUDIT.md`](AUDIT.md)）；信封损坏或函数名不符在执行前拦截，计入 `kxed_dispatch_schema_mismatch_total{reason="decode|name|version"}` 并返回 503 `dispatch_unavailable`。调用侧与接收侧共用全集群一致的 `dispatch.timeout`（默认 `5s`），超时返回 504 `dispatch_timeout`（不代表远端未执行，带副作用的 result dispatch 必须幂等）；远端 panic 返回 500 `dispatch_panic`（`Indeterminate`）而不中断底层连接。

`#[dispatch]` 首参必须写共享引用上下文 `ctx: &AppCtx`（生成的调用入口泛化为接受任意 `&impl AsRef<AppCtx>`，错误类型 `E` 须实现 `From<DispatchError>`），首参写错在编译期精确报错：

- 缺首参时报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`。
- 首参按值传递或是 `&mut` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; take the context by shared reference: write `ctx: &AppCtx` ``。
- 首参用了单段类型别名时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the type path must end in `AppCtx`, a type alias is not accepted``。
- 首参是其他无关类型时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the first parameter is the context, write `ctx: &AppCtx` before the other arguments``。

通用重试器 `CallRetry::new(attempts).backoff(d).idempotent().run(|| call())`（查尝试次数用 `run_counted`）严格按 `CallFailure::class()` 决定是否重发。自定义业务错误枚举可用 `#[derive(CallFailure)]` 声明各变体语义：

| 枚举变体属性 | `code()` | `class()` | `may_have_executed()` 与转换生成规则 |
|---|---|---|---|
| `#[call_failure(code = "x")]` | `"x"` | `Settled` | `true`（函数执行后抛出的业务定论错误） |
| `#[call_failure(code = "x", executed = false)]` | `"x"` | `Settled` | `false`（前置校验直接拒绝） |
| `#[call_failure(code = "x", class = not_executed)]` | `"x"` | `NotExecuted` | `false`（映射 HTTP 时固定绑定 503） |
| `#[call_failure(code = "x", class = indeterminate)]` | `"x"` | `Indeterminate` | `true`（附加 `after_side_effect` 可自动承接 `.after_side_effect()?`） |
| `#[call_failure(transparent)]`（可加 `from`） | 取内层字段 | 取内层字段 | 委托唯一内层字段（加 `from` 同步生成 `From`） |
| 附加 `status = 4xx/5xx` 与 `message = ".."` | 不变 | 不变 | 自动生成 `From<E> for AppErr`、`Display` 与 `std::error::Error` |

### 7.10 载荷编码与兼容

跨节点与落库的全部业务载荷（Task 输入/输出/错误/检查点、Event 载荷、Resident 消息/应答/错误、`#[dispatch]` 参数/应答）统一采用自描述的 **CBOR** 编码，框架内部控制头仍用紧凑的 postcard：

- **编码器一致性与大整数防御**：Event 与 dispatch 使用 `kxed-core` 零分配快路径 CBOR 编解码器（输出与 ciborium 逐字节一致，遇复杂 tag 自动回退 ciborium 裁决）；不定长字节串形式的大整数（CBOR tag 2/3）一律按解码失败拒绝，防止跨存储往返后类型漂移。
- **二进制字段写法**：结构体含大块字节时务必用 `Bytes`（prelude 已导出）或标 `#[serde(with = "serde_bytes")]`；裸写 `Vec<u8>` 会被 serde 当作整数数组逐字节编码，导致体积翻倍、提前撞上 64 KiB 上限。
- **滚动升级兼容矩阵**（各宏禁止写 `version` 参数，Fabric 握手交换的 `wire_shapes()` 指纹仅写 `kxed_fabric_wire_shape_mismatch_peers` 诊断告警而不阻断收发）：

| 数据结构演进操作 | 滚动升级新旧节点互通结果 |
|---|---|
| 新增字段并标注 `#[serde(default)]` | 双向互通：旧节点忽略未知新字段，新节点读旧数据时填默认值 |
| 新增字段但未标 `#[serde(default)]` | 新节点解不开旧节点发来的载荷，按下表触发解码失败 |
| 删除旧字段 | 新节点忽略旧数据残留字段；旧节点仅在该字段原标有 `#[serde(default)]` 时能解开新数据 |
| 修改字段名、字段类型或发送对端未知的枚举变体 | 确定性解码失败，绝不发生按字节错位张冠李戴 |

不同能力面遇到载荷解码失败时的归类差异如下：

| 发生位置 | 失败分类与处置结局 |
|---|---|
| Task 输入解码失败（handler 未运行） | `NotExecuted`：按重试策略退避重跑（期待滚动升级后由新节点领走），耗尽进死信 |
| Task 输出或 `durable` 事件载荷解码失败 | `Settled`：确定不可恢复，直接记失败或进死信 |
| 普通跨进程 Event 解码失败 | 丢弃该次投递并递增 `kxed_event_decode_reject_total` |
| `#[dispatch]` 参数 / Resident 消息解码失败 | `Settled`（500 `dispatch_decode_failed` / `ResidentCallError::Codec`）：在线调用不自动盲目重发 |

### 7.12 跨进程名字与改名

跨进程路由与持久化记录统一靠声明名字查找处理函数。所有宏均使用 `name` 参数，缺省取类型名或函数名，不带 crate 前缀，也不带模块路径，因此重构移动文件或拆分模块不会破坏线上兼容性：

| 声明宏 | 缺省名字来源 | 支持 `aliases` | 线上直接改名且不配别名的后果 |
|---|---|---:|---|
| `#[task]` | 结构体类型名 | 是 | 存储中旧名字的在途记录无人认领 |
| `#[dispatch]` | 函数名 | 否 | 滚动升级混跑期新旧节点互拒（503），调用方改投或回退 |
| `#[event]` | 结构体类型名 | 否 | 新旧节点互丢该事件，WebSocket 客户端收到的 `kind` 改变 |
| `#[on(E, durable)]` | 订阅函数名 | 是 | 在途投递记录找不到订阅者，重试耗尽后进入死信 |
| `#[resident]` | 结构体类型名 | 否 | 等同于新建一类实体，放置哈希与 wire 键全部改变 |
| `#[handles]` | 消息类型末段名 | 否 | 未注册该消息的 owner 收到新名字返回 `ResidentCallError::NotRegistered` |

命名校验与已上线声明平滑改名三步法：

- **编译与启动双重防撞**：名字限 `1..=256` 位无空白可见 ASCII（`kxed.` 前缀归框架内部保留；旧参数 `identity`、`namespace`、`message`、`version`、`kind` 编译报错）。同一二进制内重名或 64 位 `key_of` 哈希碰撞在启动前直接拦截（Task 与 dispatch 重名分别以 `Task name` / `dispatch name` 开头、以 `give one of them #[task(name = "..")]` / `#[dispatch(name = "..")]` 结尾）。
- **平滑改名三步走**：
  1. 用 `name = "旧名字"` 锁死原名；若确需换新名，在 `#[task]` 或 `#[on(E, durable)]` 上补 `aliases = ["旧名字"]`（仅给原缺省函数补写显式 `name` 时，`durable` 订阅会自动兜底匹配原函数名）。
  2. 发版前对新旧二进制分别执行 `./app config check`，比对报告 `name:` 段落确认无意外消失的 `task` 或 `durable` 条目。
  3. 发版完成后调用 `TaskService::requeue_dead` 重放升级窗口落入死信的记录。

## 8. Presence、push 和 broadcast

Presence 维护全集群连接位置索引，支撑单播 `ctx.push(uid, event)`、房间广播 `ctx.broadcast(topic, event)`、全端踢下线 `ctx.disconnect_user` 与在线成员查询。容量上限、混合逻辑时钟 LWW、收敛期有界扇出与权威快照自愈合同见 [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)。

## 9. Resident：有状态长期实体

Resident 为业务提供集群级单实例有状态实体：任意时刻每个 `(NAME, ResidentId)` 至多在一个节点上激活，同一实体的消息在私有邮箱内严格串行，归属由放置视图经 HRW 现算而不依赖外部锁表。节点迁移时框架不拷贝内存，新 owner 一律经 `activate` 从业务数据库重建并在 `deactivate` 按单调围栏 `ctx.fence()` 条件写回：

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Activating: call / notify 到达且通过接管门控
    Activating --> Active: activate 从存储重建成功
    Activating --> Absent: activate 失败
    Active --> Active: 串行执行 handle 与周期 tick
    Active --> Deactivating: 空闲到期 / 视图迁移 / 停机 drain
    Deactivating --> Absent: deactivate 落盘完成或超时回收
```

核心编程接口与一致性规则（完整细节见 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)）：

- **声明与强类型消息分派**：在 `impl Resident for T` 上标 `#[resident(..)]` 编写 `activate`、`tick`、`deactivate`；每种消息单独实现带 `#[handles]` 的 `impl Handles<M> for T`（漏写 `#[handles]` 时首个报错是 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``）。调用写一行 `ctx.resident::<R>(id).call(msg).await?`，直接拿到该消息对应的 `Reply` 类型。
- **周期回调 `tick` 与空闲隔离**：标 `#[resident(tick = "5s")]` 开启周期回调，与 `handle` 在同一循环串行共享 `&mut self`；`tick` 不重置空闲计时（常驻实体须写 `idle = "0s"`），报错或 panic 只计 `kxed_resident_tick_error_total` 而不销毁实例。
- **框架自动重试与调用方分类**：`call`、`call_until` 与 `notify` 按 `residents.call_retry.*` 对确定未进过 handler 的 `Unavailable` 与 `Busy` 做带截止保护的半程抖动重试（计 `kxed_resident_call_retry_total`），对可能已执行的 `Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 绝不自动重试。
- **确认候选节点**。至少 `fabric.placement.quorum` 个节点的探针指纹必须一致。失联或冻结节点的租约在 `lease_duration` 内到期。节点停止服务，恢复前清理旧状态。
- **接管**。新 owner 激活前，需要等全部前任确认释放，或等离开保持期结束（默认 7.5 秒）。两种情况都要继承前任最大的 `fence`。
- **就绪检查**。承载 Resident 的节点首次获准接管前，或连续 degraded 超过 30 秒时，`/readyz` 报告未就绪。

## 10. N=1、N>1 和进程能力

### 10.1 N=1

零配置启动时（`fabric.discovery.mode` 省略且 `fabric.seeds` 为空，归入 `"none"`），Fabric 在回环随机端口拉起本地底座，成员视图仅含本实例，不发任何外部探测包；所有协议与后台能力走内存快路径（本地 Task 仍做一次有界编码校验以保持行为完全一致）。默认监听地址如下：

| Config key | 默认值 |
|---|---|
| `server.http.bind` | `127.0.0.1:8080` |
| `server.websocket.bind` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `127.0.0.1:9443`，`server.tcp.listeners.<name>.bind` 的缺省 |
| `server.udp.bind` | `127.0.0.1:9444`，`server.udp.listeners.<name>.bind` 的缺省 |
| `fabric.cluster.bind` | 空：未配 `fabric.cluster.bind` 且未配 `fabric.seeds` 时默认取 `127.0.0.1:0`（内核分配端口，同机多个应用互不冲突），配置 `fabric.seeds` 非空时取 `127.0.0.1:7900` |
| `fabric.gossip.bind` | 空，取 cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时也取 0 |

### 10.2 N>1

按环境在 `fabric.discovery.mode` 中选定组网方式（`"multicast"` 本机/局域网组播、`"storage"` 云 VPC 共享控制表、或 `"seeds"` 搭配 `fabric.seeds`）并配好私网 `bind` / `advertise`（或 `fabric.advertise_cidr`）后，多实例通过成员面收敛存活视图并维持全网状双向加密 TCP Session：

- **无锁成员投影**：每 100ms 采样队列深度与连接数，取 `NodeId` 最小的至多 32 个节点生成不可变的 `MembershipProjection` 经 `ArcSwap` 发布，选路热路径零锁读取。
- **内存与持久任务选路分工**：默认持久 Task 由共享存储按租约竞争领取；显式内存模式 Task 与 `#[dispatch]` 读取成员负载快照选最小队列深度节点投递（队列深度含本机排队、本机运行及已占槽的远端入站执行）。
- **实例上限**。全网状连接与每轮探针的成本为 `O(N²)`，集群[最多支持 32 个活实例](../how-to/SCALING.md#32-个活进程上限)。超过上限时，`kxed_fabric_over_capacity` 变为 `1` 并记录错误日志。
- **超限影响**。Resident 和显式内存 Cron 进入 `over_limit`，拒绝新激活。HTTP、WS、TCP、UDP、持久 Task 与持久 Cron 继续服务。已收敛节点的 `/readyz` 仍返回 200。

### 10.3 配置派生能力

先按 `server.role` 限定进程能承担的工作，再分别读取 `server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled`。三个开关默认开启。角色禁止的工作无法用布尔开关重新启用。

| `server.role` | 业务 HTTP、WS、TCP、UDP | 领取任务 | 扫描 Cron |
| --- | --- | --- | --- |
| `all`（默认） | 按公开入口开关 | 按执行开关 | 按调度开关 |
| `web` | 按公开入口开关 | 关闭 | 关闭 |
| `worker` | 关闭 | 按执行开关 | 按调度开关 |

- 当执行或调度至少启用一项，`PluginRun::has_background_workers()` 才为真。`web` 角色的 `TaskSettings::scheduling_enabled` 严格随 `ProcessCapabilities::TASK_SCHEDULING` 置为 `false`：不跑 `start_cron`、`start_prune` 及普通/图 root 任务领取；`App::crons` 声明仅保留本地展示元信息，不读写共享存储，可安全通过 `KXED__SERVER__ROLE` 在三角色间切换。
- `web` 角色跳过 `spawn_worker` / `spawn_batch_worker` 后台循环（如 `AuthPlugin` 过期会话清理、`IdentityPlugin` 数据清理、`OAuthProviderPlugin` 登出投递与清理、各类 Outbox Relay 与 `RollupsPlugin` 调度），同时保持只读同步与入站处理正常运行：`IdentityPlugin` 的只读 Settings 策略同步（`identity-settings-sync`）在全角色运行，已注册的 [Mesh 领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)仍可入站消费；若配置了 `domain_events` 出站路由却缺少有效投递通道（如未启用 `MeshPlugin` 且无自定义通道/Webhook 桥接），预检与启动期直接拒绝而非静默丢事件。
- 启用 `OAuthProviderPlugin` 却运行在无后台工作者的进程（如纯 `web` 角色）时，启动向 `kxed::oauth_provider` 打印 `warn`，提示需配套部署至少 1 个 `worker` 实例。`MeshPlugin` 在 `worker` 角色且 `mesh.listen_in_worker = false`（默认）时跳过绑定 `mesh.bind`，仅保留出站拨号。
- `residents.hosting.enabled` 还受[任务执行能力约束](CONFIGURATION.md#推导默认值与键间约束)。关闭业务入口时，探针位置取决于[运维端口配置](CONFIGURATION.md#进程角色与监听)。仅在 Worker 角色启用的独立监听检查实际角色，不根据布尔开关推测。
- **双端资格防御**：跨节点投递在占槽前先做本地资格预检（不符直接回 `Busy`），接收端二次核验能力位，误达帧直接丢弃并计 `kxed_task_remote_reject_total{reason="busy"}`。

## 11. 统一 Config Repository

全框架、官方插件与业务代码共用同一个不可变的 `ConfigRepository`：

- **单一声明宏 `#[derive(Deserialize, ConfigSection)]`**：配置段名默认取结构体名去掉 `Config` 后缀的 `snake_case`，字段用 `#[config(default = ..)]` 指定编译期类型安全的默认值，未标默认值的字段自动成为必填项；支持 `check = f` 自定义跨字段校验、`owners = [P]` 绑定所属插件及 `cluster_consistent = ["key"]` 标记集群一致键。业务中调 `ctx.config::<MyConfig>()?` 读取。
- **启动期 fail-closed 拦截**：任何拼写错误、缺必填项或悬空配置段均在启动任何插件前直接阻断（不静默回退默认值）：

| 配置异常条件 | 返回错误变体与处置 |
|---|---|
| 显式指定了 `KXED_ENV`，但配置目录下既无对应环境子目录、无加密凭据也无 `.env.<env>` | `ConfigError::MissingEnvironment` |
| 在 `.env.<env>` 覆写文件内部再次定义环境选择键 `KXED_ENV` 或 `KXED_CONFIG_DIR` | `ConfigError::EnvironmentSelector` |
| `credentials/<env>.toml.enc` 存在但缺 `KXED_CREDENTIALS_KEY`、密钥错误、密文被篡改或环境名不匹配 | `ConfigError::Credentials`（报错绝不泄露明文或密钥） |
| 存在无任何 `ConfigSection` 认领的未知顶层配置段（`config.strict` 默认 `true`） | `ConfigError::UnclaimedNamespaces`（设 `false` 降级为 warn） |
| 为某个插件写了配置值，但当前 `App` 并未注册该插件且未调 `uses_config` 声明自用 | `ConfigError::UnregisteredOwners`，文案以 `config sections are read by plugins this App does not register: <namespace> (<plugin>)` 开头 |
| `residents.*` 取值越界或违反跨字段时序公式 | 按公开键名报错（见 [`RESIDENT.md` 第 8 节](../../crates/runtime/docs/RESIDENT.md#8-配置)） |

配置加载完成后，框架向 `kxed::config` 打印一条仅含文件路径与来源（不含任何配置值）的 `configuration loaded` info 日志，代码内可调 `ConfigRepository::sources()` 审计配置来源。

## 12. 有界接纳和错误语义

kxed 全链路严禁使用无界队列掩盖背压：Fabric 本机邮箱限 4096 条 / 16 MiB，每条远端 Session 收发各限 256 条 / 8 MiB（最后 1 个槽专供 24 字节放置探针），Reply 槽预留 256 个（单槽按 67630 字节计），所有连接、Task、Event 与 UDP 通道均受条目数与字节数双重配额管辖。

同步投递拒绝统一由 `#[non_exhaustive]` 的 `Reject` 表达，任一变体均证明目标 handler **确定未执行**：

| `Reject` 变体 | 物理含义 | `class()` | `code()` |
|---|---|---|---|
| `Busy` | 目标有界队列、字节预算或传输信用已满 | `NotExecuted` | `busy` |
| `Closed` | 本进程或目标通道正在停机关闭 | `NotExecuted` | `closed` |
| `PeerDead` | 目标远端 Session 不存在或投递前断开 | `NotExecuted` | `peer_dead` |
| `NoRoute` | 目标路由或 kind 不存在（门面 `push` 已将用户离线转为 `Ok(false)`） | `Settled` | `no_route` |
| `TooLarge` | 超出单帧上限（Fabric/TCP/WS 为 65536B，UDP 为 65507B，未绑 UDP 放大超 3 倍，uid 超 65408B） | `Settled` | `too_large` |
| `Encode` | 本机序列化报错 | `Settled` | `encode_failed` |

跨进程投递保证分为清晰的三层，调用方不得混淆：

1. **同步拒绝（第 1 层）**：帧未能进入本地发送队列，目标 100% 未执行。
2. **入队接纳（第 2 层）**：`emit`、`broadcast` 与已知路由 `push` 返回 `Ok`，仅代表发送队列已收下（Fabric 内部 `tell_acked` 代表已进入对端有界接收队列，不代表业务 handler 已跑完；`PushError::Unconfirmed` 处于 1、2 层之间，归为 `Indeterminate`）。
3. **业务执行完毕（第 3 层）**：仅由 `#[dispatch]`、`ResidentRef::call` 与 `TaskHandle::output` 等等待应答的接口提供。

底层 Fabric 帧边界、信用回收与取消协议不变式：

- **整帧原子读取与溢出策略**：Session 读取器仅在收齐完整长度头、帧体并通过 AES-256-GCM 认证后才入队（半截 EOF 直接拆毁该 Session）。信用在 `0..=256` 严格流转：

| Session 异常边界 | 读取器处置行为 | 计入指标 |
|---|---|---|
| 收到越界溢出的 `Credit` 控制帧 | 立即断开该异常 Session | 无 |
| 极端信用失步导致 256 槽入站队列已满 | 淘汰队首最旧一帧释放配额（Ask 回结构化 `Busy`，Tell 按至多一次丢弃），保持连接不断 | `kxed_fabric_inbound_drop_total` |
| 8 MiB 入站字节预算不足 | 直接拒绝当前新帧，不淘汰已入队旧帧 | 无 |
| 对端先发 `Departing` 优雅断开 / 意外断连 | 优雅断开照常消费剩余 Tell；意外断连丢弃残留帧并记指标 | `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

- **零拷贝批量加密与 RAII 取消**：跨节点广播在进入各 Session 写缓冲前共享同一份 `Bytes` 载荷，由写协程按批次拼包加密写出。远端 `Ask` 调用方丢弃 Future 或超时会自动经高优先级控制通道发送 `CancelAsk` 释放对端最多 1024 个在途槽位中的对应协程与内存租约。

### 12.1 跨能力调用一览

在任意业务上下文（[第 5.1 节](#业务上下文)）中发起跨能力调用的入口、写法与返回错误类型总表如下：

| 扩展 Trait / 入口 | 标准调用写法 | 返回错误类型 |
|---|---|---|
| `AppCtxTasks` | `ctx.submit(task)`（链式 `.at`/`.after`/`.key`/`.retry`/`.within`）`.await`；`lookup_task`、`schedule_cron`、`declare_cron`、`cron_schedules`、`lookup_cron` | `TaskSubmitError`、`TaskLookupError`、`CronScheduleError`、`CronReadError`、`CronLookupError` |
| `TaskHandle` / `CronHandle` | `status().await`、`output().await`、`outcome().await`、`cancel().await`、`occurrences(cursor, limit).await` | `TaskStatusError`、`TaskOutputError<E>`、`ResultReadError`、`TaskControlError`、`CronControlError`、`CronReadError` |
| `MapCtx` | `emit_child(key, child).await`、`emit_children(children).await`、`seal().await`、`ChildKey::new` | `MapEmitError`、`TaskKeyError` |
| `AppCtxEvent` | `ctx.emit(event)`（链式 `.key(k)` / `.within(&txn)`）`.await`；持久订阅内 `ctx.delivery_key()` | `EmitError` |
| `AppCtxResidents` | `ctx.resident::<R>(id).call(msg).await`、`call_until(..).await`、`notify(msg).await` | `ResidentCallError<E>` |
| `AppCtxPush` | `ctx.push(uid, event).await`、`ctx.broadcast(topic, event).await`、`ctx.subscribe_topic(topic)` | `PushError`、`BroadcastError`、`Reject` |
| `AppCtxPresence` | `is_online`、`is_online_local`、`online_count`、`online_count_local`、`topic_connection_count_local`、`has_topic_subscribers_local`、`topic_members(topic, limit).await`、`topic_presence(topic, limit)`、`has_topic_presence(topic)`、`topic_presence_count(topic)`、`disconnect_user(uid, reason)`（见 [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)） | 前六项无错（服务停止后回离线/0/false）；成员与 presence 查询回 `TopicMembersError`；`disconnect_user` 回 `PushError` |
| `#[dispatch]` 函数 | `func(&ctx, arg1, arg2).await` | 业务错误 `E`（框架错误经 `From<DispatchError>` 转入） |

`CallFailure::class()` 给出重试分类。`can_retry(idempotent)` 判断是否允许再次调用，实际还要看尝试次数和剩余时间。下表的 HTTP 状态适用于 `call_failure_error_of` 转换的错误。

**写请求不能只按状态码重发。** 没有显式分类的 `AppErr` 会从状态码推导分类。比如 `503 ledger_commit_indeterminate` 会推导出 `NotExecuted`，但账本可能已经提交。`transaction_for` 在 `Body` 阶段超时也可能返回 503，此时闭包可能产生过外部副作用。先按[写请求排错步骤](ERRORS.md#写请求收到-503-或-504)核对业务结果。

| `FailureClass` | 分类含义 | `can_retry(idempotent)` | 常见 HTTP 状态码 | 典型机器码示例 |
|---|---|---|---|---|
| `NotExecuted` | 当前调用按未执行处理，例如队列已满时接纳失败 | 恒为 `true` | 固定 `503`（自动补 `Retry-After: 1`） | `busy`、`closed`、`peer_dead`、`task_storage_unavailable`、`task_storage_busy`、`resident_unavailable`、`resident_busy`、`dispatch_unavailable`、`database_unavailable`、`database_busy` |
| `Indeterminate` | 请求已发出或运行中异常，副作用可能已落库 | 仅 `idempotent = true` 时为 `true` | `504`、`502` 或 `500` | `task_commit_unknown`、`task_timeout`、`resident_timeout`、`resident_interrupted`、`dispatch_timeout`、`dispatch_panic`、`push_unconfirmed`、`database_connection_lost` 及普通 500 |
| `Settled` | 已经得到确定结果，应先处理失败原因 | 恒为 `false` | 对应 4xx 或确定性 500 | `not_found`（404）、`too_large`（413）、`task_idempotency_conflict`（409）、`resident_invalid_id`（400）、`encode_failed` 与 `task_origin_forbidden`（500） |

## 13. 生命周期

`App::supervise()` 在启动前注册 SIGINT 与 SIGTERM 监听（`App::run()` 等价于 `supervise()` 后立即调 `wait()`）。启动期收到信号会安全中止并逆序回滚已启动插件；运行期遇到任何插件终局故障或 Fabric 核心协程异常退出时，触发 `plugin failed terminally: ...` 完整停机并以非零状态码退出交由宿主机拉起。

信号停机期间若收到**第二次信号**，立即调 `std::process::exit(1)` 强制终止（不刷残余异步日志缓冲，排查停机卡死以 Prometheus 最后抓取的 `/metrics` 与编排器耗时记录为准）。

进程停机与[任务预排空](../how-to/OPERATIONS.md#任务排空与恢复)分开。下面按默认预算展示 SIGTERM 后的顺序。配置专用退出窗口时，应给容器和服务管理器预留调度时间。

```mermaid
flowchart LR
    p0["阶段 0：SIGTERM 摘流等待 (5s)"] --> p1["阶段 1-7：Plugin 排空与释放 (12s 共享目标)"]
    p1 --> p2["阶段 8：Fabric 收尾 (3s)"] --> p3["Runtime 阻塞池兜底 (2s)"]
    p3 --> p4["默认时间合计 22s，另计超时后的资源清理"]
```

0. **摘流缓冲（仅 SIGTERM 触发）**：`/readyz` 立即翻为 503 `draining`，但业务端口继续正常接纳请求达 `server.shutdown.drain_delay`（默认 5 秒，设 `0s` 跳过），等入口负载均衡器摘除本节点流量（SIGINT 与代码调 `shutdown()` 直接跳过此步）。
1. **关闭外部准入**。已有 HTTP 连接上的新请求返回 503。广播 `work_intake=false` 后，本机退出 Task 和 dispatch 候选集。旧路由返回 `Closed`，上游可改投。Resident 仍为在途请求服务。
2. **全图逆序 `begin_drain`**：所有插件关闭新工作入口（Resident 停止新冷激活与接管），不阻塞等待。
3. **排空连接**。先等待 HTTP 监听循环退出并释放端口，再排空在途请求和已建立的连接。HTTP/2 发 GOAWAY，内置 SSE 发 `kxed.drain`。到期未完成的流式 gRPC 返回 `CANCELLED`，WebSocket 发送 `Close(1012, "service_restart")`。客户端应重连。
4. **Task 根门控关闭**：停止从数据库领取新任务与扫描 Cron，允许本机已领在途任务图跑完子任务与结算。
5. **等待在途任务**。单次最多等 `server.shutdown.task_drain`（默认 3 秒，并受 `server.shutdown.timeout` 总预算扣减预留后的剩余时间约束）。超时后取消未完成的执行，交还持久租约。清理成功时只记录警告，清理失败时返回错误。
6. **Mailbox 与 Resident 排空**：清理远程消息通道，随后 Resident 撤销 `resident_hosting`、以 `Shutdown` 停用落盘全部激活实体，并向对端回复交接握手。
7. **全图逆序 `shutdown`**：所有上游异步工作归零后，依次释放 Presence（限时 1s 流式发 Evict 与最终 `Empty` 快照，遇已崩溃对端自动放弃计 `kxed_presence_final_snapshot_abandon_total` 而不卡死退出）、Event、数据库连接池与自定义状态。
8. **底座与阻塞池兜底**：`FabricKernel` 用独立 3 秒预算关闭全网状会话与 gossip；最后 `#[kxed::main]` 对多线程 Tokio 运行时执行至多 2 秒的 `shutdown_timeout` 回收残余文件读取阻塞线程。

5 秒摘流、12 秒插件排空、3 秒 Fabric 收尾、2 秒阻塞池退出，按默认值相加共 22 秒。部署窗口为 30 秒时，名义上仍留 8 秒。插件保底清理和核心屏障可能继续消耗时间。可通过 `server.shutdown.timeout` 及各排空窗口调整插件停机预算（见[配置参考](CONFIGURATION.md#配置键)），调大后应同步放宽[部署环境](../../deploy/README.md)的终止期限。

## 14. 可观测性

设置 `server.management.bind` 后，在运维端口查询进程状态或控制排空。

| 请求 | 结果 |
| --- | --- |
| `GET /stat` | 本节点快照 |
| `GET /stat?cluster=1` | 2 秒内并发采集活节点。与 `/metrics` 共享并发配额，重复进入返回 429 |
| `GET /drain/tasks` | 查询 `draining` 和 `in_flight`。`in_flight` 是在途 Task 与持有 `BackgroundBatchGuard` 的后台批次之和（覆盖清单见[扩容指南](../how-to/SCALING.md#backgrounddrain-排空覆盖清单)）。未启用 Task 且没有后台批次时分别为 `false` 和 `0` |
| `POST /drain/tasks` | 停止领取任务和触发 Cron，取消 `BackgroundDrain::token()` 并让 `try_enter_batch()` 拒绝新批次，通知在途任务排空 |
| `DELETE /drain/tasks` 或 `POST /drain/tasks/resume` | 解除预排空，后台批次换新令牌后恢复，返回当前状态。成功为 200，进程已开始停机时为 409 |

`GET /metrics` 始终输出带完整 `# HELP` 与 `# TYPE` 的核心 Prometheus 指标族（应用经 `kxed::metrics` 宏打的业务指标自动排在核心指标之后、`metrics_renderer` 追加文本之前）：

- **Runtime 与 Procedure**：`kxed_ready`、`kxed_build_info{kxed_version,app_version,hello_version,revision,kxed_revision,panic_strategy}`、`kxed_handler_panic_total`、`kxed_handler_slow_polls_total{surface}`、`kxed_log_line_drop_total`、`kxed_error_report_drop_total`、`kxed_dispatch_schema_mismatch_total`、`kxed_procedure_calls_total` 与 `kxed_procedure_stream_frames_total`。
- **连接与 HTTP 请求**：连接池 `kxed_connection_*` 与监听 `kxed_listener_error_total`；HTTP 请求 `kxed_http_request_*`、`kxed_http_responses_total`、`kxed_http_handler_timeout_total`、`kxed_http_request_duration_seconds`（1024 路由模板上限，溢出归 `overflow`）及运维通道 `kxed_http_operation_*`。
- **Task 与 Cron**：队列水位 `kxed_task_ready_*`、`scheduled_*`、`running_items`、`roots`、`children`、`results_*`；执行统计 `kxed_task_start_total`、`terminal_total`、`reject_total`、`attempt_total`、`panic_total`、`duration_seconds`、`queue_wait_seconds`；存储健康 `kxed_task_storage_*` 与未认领记录 `kxed_task_unregistered_name_records`；定时调度 `kxed_task_cron_*`。
- **Fabric、Presence、Event 与 Resident**：传输信用与会话 `kxed_fabric_*`（含峰值节点 `kxed_fabric_peak_live_nodes`，缩容后可调 `Running::reset_fabric_peak_live_nodes()` 复位）、PSK 轮换 `kxed_fabric_psk_accept_total`、放置探针 `kxed_fabric_placement_*`；在线路由 `kxed_presence_*` 与房间广播 `kxed_topic_*`；事件扇出 `kxed_event_*`；有状态实体 `kxed_resident_*` 与放置门控 `kxed_placement_*`。
- **可选界面、官方插件与 TLS**：开启对应 feature 时分别输出 `kxed_livecell_*`、`kxed_security_*`、`kxed_session_*`、`kxed_auth_*`、`kxed_authz_*`、`kxed_i18n_*`、多节点进程内存储分裂告警 gauge（`kxed_security_rate_limit_process_local_clustered`、`kxed_session_store_degraded`、`kxed_cache_degraded`）以及证书过期时间戳 `kxed_tls_certificate_expiry_timestamp_seconds`（标签全集见 [DESIGN 第 18.2 节](../concepts/DESIGN.md#182-metrics)）。

#### Task 指标的计数口径

跨节点求和即可得到集群全局精确任务统计：

- **执行尝试与耗时直方图**：`attempt` 计每次实际运行（含重试前失败）；`kxed_task_duration_seconds` 统计从接纳到终态的完整墙钟秒数，`kxed_task_queue_wait_seconds` 统计 Normal 任务从到期可跑到被 worker 领走的实际排队等待秒数（桶边界覆盖 `5ms..3600s`）。
- **终态唯一次数 `kxed_task_terminal_total`**：持久模式下仅在存储层 `finish` 提交胜出时记 1 次，租约丢失、停机让出与直接库内取消（另计 `kxed_task_cancel_total`）均不重复记终态；`Map/MapReduce` 图任务另以 `kxed_task_graph_phase_*` 分阶段记录 `prepare|map|children|reduce|settle` 耗时。

#### Plugin 健康与运行时日志

- **依赖探测软摘除**：Redis 与 SeaORM 后台健康检查连续失败达阈值（默认 3 次）时置 `not_ready_soft`，使 `/readyz` 返回 503 且 `kxed_plugin_ready = 0`，但不关闭进程准入；探测恢复自动回置为 1。
- **零载荷隐私日志纪律**：框架自身输出的所有网络、Task、Event、Resident 与 panic 日志仅包含结构化元字段（`category`、`status`、`protocol`、`request_id`、`TaskId` 与源码 `location`），**绝不打印请求体、任务载荷、uid 原文、`AppErr` 业务文本或 panic 字符串**。

#### 启动提示与协议错误分级

进程启动期针对常见安全与环境隐患输出单次 target `kxed::runtime` 诊断：

| 触发条件 | 级别 | 日志原文 |
|---|---|---|
| 全图就绪开始接流量 | INFO | `kxed ready`（附版本、节点 ID 与全部监听地址字段） |
| 公网端口绑在非回环地址、未装 `SecurityPlugin` 且显式开了 `allow_without_security = true` | WARN | `<key> <bind> is reachable beyond loopback without SecurityPlugin (server.http.allow_without_security = true): no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit; only server.http.max_body_bytes bounds request bodies` |
| 开启公开连接、未装 `SecurityPlugin` 但监听在回环地址 | INFO | `HTTP listener is bound to loopback without SecurityPlugin: no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit in this process; if a reverse proxy on this host serves it publicly, register SecurityPlugin (facade feature security)` |
| 装了 `SecurityPlugin` 绑在回环但 `trusted_proxy.policy` 仍为 `unset` | WARN | `HTTP listener is bound to loopback while security.trusted_proxy.policy is unset: if a reverse proxy on this host serves it, every client shares the proxy IP and one rate-limit bucket; set it to "forwarded_headers" when that proxy sets X-Forwarded-For, or "peer" when clients connect directly` |
| 关闭公开连接的后台进程把 HTTP 探针端口绑到了通配或公网地址 | WARN | `this process has server.public.enabled = false but its HTTP listener is bound to a wildcard or public address: /metrics, /healthz and /readyz are served there without authentication; bind it to loopback or a private network address, or probe server.management.bind instead` |
| 使用 `panic = "abort"` 编译 | WARN | 见[第 4 节](#4-入站执行模型) |
| Linux glibc 环境未设置 `MALLOC_ARENA_MAX` | INFO | `MALLOC_ARENA_MAX is not set; glibc creates up to 8 malloc arenas per core, set it (for example to 2) to bound resident memory` |

长连接与数据报协议无 HTTP 响应状态码承载错误（HTTP 未出响应前断连计入 `kxed_http_request_abandon_total{reason="client_gone|shutdown_abort"}`），统一按下表分级限频记日志：

| 协议与错误来源 | 对应状态码 | 日志级别与限频计数 | 结构化字段 |
|---|---|---|---|
| WS 入站超限/协议违规/坏 UTF-8；TCP 解码失败或半帧断开；WS/TCP/UDP handler 返回 4xx | 400 / 4xx | `DEBUG`（TCP codec 若给 5xx 则升为 `ERROR`） | `category="client_error"`、`lifecycle="finished" \| "decode"` |
| WS / TCP / UDP handler 返回非 503 的 5xx | 5xx | `ERROR`（每协议每 30s 一条附 `suppressed`，计 `kxed_protocol_error_total`） | `category="app_error"`、`lifecycle="finished"` |
| WS / TCP / UDP handler 返回 503 过载拒绝 | 503 | `WARN`（每 30s 一条，计 `kxed_protocol_busy_total`） | `category="overload"`、`lifecycle="finished"` |
| 远端 Tell 被本机邮箱拒收 / 慢读连接满 120s 被驱逐 | `Reject` / 无 | `WARN`（拒收每 30s 一条；驱逐计 `kxed_connection_stall_evict_total`） | `kind`、`reject` / `status="evicted"` |
| 自定义 TCP codec `encode` 失败；任意协议或 `#[dispatch]` handler（含析构）panic | 500 / 504 | `ERROR`（panic 计 `kxed_handler_panic_total`，不拆毁 Fabric Session） | `category="panic"`、`location` |
| 单次写出卡顿超 60s（或 HTTP `write_idle_timeout`）/ 终止后 1s 排空超时 | 无 | `WARN`（计 `kxed_connection_write_timeout_total{phase="write"\|"drain"}` 并关 socket） | `category="io" \| "timeout"`、`handler="writer"` |
| WS/TCP 对端正常离开（`recv` 回 `None`）/ TCP 写遇对端断开 / UDP 远端不可达 | 无 | 对端正常离开不记日志；后两者记 `DEBUG`（UDP 本端错误每 30s 记 `WARN`） | `handler="writer"` |
| 监听套接字 `accept` / `recv` 遇本机句柄耗尽（`EMFILE` / `ENOBUFS`） | 无 | `ERROR`（计 `kxed_listener_error_total`，休眠 1 秒后自愈重试不退出监听） | `status="retrying"`、`handler="listener"` |
| WebSocket 写协程丢弃未过出站校验的帧 | `Reject` 状态码 | 4xx 记 `WARN`，5xx 记 `ERROR` | `category="validation"`、`lifecycle="encode"` |

#### panic hook 的作用域

`App::start` 与 `App::run` 安装进程级 panic hook。框架在以下范围内记录源码行号，隐藏 panic 原文。

- HTTP、WS、TCP 和 UDP 处理函数及其 Future 析构，TCP 编解码器。
- `#[dispatch]`、Event、Task（Normal、Map、Reduce）和 Resident 生命周期回调。

其他范围沿用原 hook，包括业务自行用 `tokio::spawn` 启动的任务。应用若需在进程内捕获未处理 panic 并避免在业务线程执行昂贵符号化，可显式调用 `kxed::logging::install_panic_hook`（或 `install_tracing_panic_hook`）安装后台符号化 hook（配置 `PanicHookOptions`，返回 `PanicHookGuard` 支持显式 `wait_flush` 与 `dropped_total`，上报体为 `PanicReport`，主线程 panic 时按 `main_thread_flush_timeout` 同步刷盘并默认链式调用原 hook）。

对于需要对接本机 `node_exporter` textfile collector 的无 HTTP 端口进程或边车导出场景，`kxed::logging` 提供 `PrometheusMetricKind`、`PrometheusMetric`、`PrometheusSample`、`render_prometheus_text` 与 `PrometheusTextfile`（同目录 `.tmp` 暂存写入、Unix 默认 `0o644` 权限与原子 `rename`，同时支持异步与同步写入）。

#### 告警规则与抓取边界

配套 Prometheus 告警规则分四个文件维护在 [`deploy/observability/README.md`](../../deploy/observability/README.md)，Grafana 面板位于 [`grafana-kxed.json`](../../deploy/observability/grafana-kxed.json)。所有生产部署模板均在入口反向代理屏蔽 `/metrics`，仅允许从本机回环或私网 Pod IP 抓取。

## 15. 安全和部署示例

生产环境的端口隔离、密钥轮换与代理边界见[安全说明](../../SECURITY.md)。部署模板和回退步骤见[部署指南](../../deploy/README.md)。

## 16. 完成和验收

检查命令见[贡献指南](../../CONTRIBUTING.md#本地门禁)。故障恢复条件见[可靠性场景](../maintainers/RELIABILITY.md)。
