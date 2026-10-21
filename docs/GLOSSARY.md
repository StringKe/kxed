# 术语表

kxed 文档里反复出现的术语在这里各给一两句定义和主文档位置。定义只说明是什么，行为细节以主文档为准。

`actor`、`command`、`Denied` 与 `Forbidden`、`event`、`generation`、`guard`、`kind`、`key`、`notify`、`Notification`、`policy`、`publish`、`routes`、`scheme`、`session`、`Table` 与 `Record`、`tenant`、`webhook`、`widget` 与「删除账户」各有几个含义或几种叫法，文末的[多义词](#多义词)逐条分开；`TotpRekey` 在 auth 与 Fly 各有一份同形的类型，`DeadLetter`、`DeadLetterReplay` 与 `RelayReport` 在 Task、notify、search 之间共有字段同名，`AccountProfile` 与 `ViewerProfile` 都描述 Fly 的当前账户（前者是账户页可编辑的记录，后者是只读的展示资料），`Identity` 与 `RequestViewer` 都是 handler 里的请求身份，`AppCtxLivecell` 与 `LivecellAppCtx` 名字只差语序，见[平行类型](#平行类型)；多义词一节另说明 `push`、`broadcast` 与 `notify` 怎么选，含 Livecell runtime 同名而寻址不同的 `push` 与 `broadcast`。

术语按读者分三节：写业务代码的人读第一节；部署和值班的人再读第二节；第三节是框架内部机制，排查 Fabric 与放置问题或改框架时才需要。第一节又分两部分：只写 HTTP、WebSocket、Task、Event 与 Resident 的后端读「后端能力」，用 Livecell、SDUI 或 Fly 写页面时再读「Livecell、SDUI 与 Fly」。每张表里英文术语按字母序在前，中文术语按拼音序在后。

第一次用 kxed、跟着 [上手教程](guide/README.md) 写单进程应用时，先读这 9 条就够：facade、Reject、CallFailure、[失败分类](#失败分类)（NotExecuted、Indeterminate、Settled）、Resident、topic、Uid、name（跨进程名字）、持久模式。其余条目在用到对应能力或排查时再查；跑多进程前再读第二节的 seeds、expected_nodes、quorum、degraded、readiness、takeover settled 与进程内承认。

## 应用开发

### 后端能力

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| acting_as | `TestApp::acting_as(principal).await`（`auth` feature）：在默认 guard 上签发真实 token，返回带这个 token 的 `TestClient`；`acting_as_on(guard, principal)` 指定 guard。`with_accounts()` 的账户表要先用 `create_account(username, password)` 造账户 | [testing README](../crates/kxed/src/testing/README.md#以用户身份发请求) |
| AfterTrigger、AtTrigger、InstanceTrigger、TriggerError（Task 触发方式） | 一条 Task 什么时候开始执行：`InstanceTrigger` 是单次触发，取 `Now`、`At(AtTrigger)`（绝对时刻）或 `After(AfterTrigger)`（相对时长）；Cron 计划另由 `CronSchedule` 给出。延迟为 0、超出触发上限或 Cron 表达式不合法时返回 `TriggerError`，执行中的 Task 经 `TaskOrigin` 读回自己的来历 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| aliases | `#[task(aliases = ["OldName"])]` 与 `#[on(E, durable, aliases = [".."])]`：改名后的声明按旧名字接回已落库的记录与在途投递 | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| AnalyticsQuery、AnalyticsRows、RawQuery（search 分析查询） | `search` feature 的分析面：`AnalyticsQuery` 按 `Dimension` 分组、按 `Metric` 聚合，`Interval` 按 UTC 时间分桶，`Having` 按 `Comparison`（`Eq`、`Gt`、`Gte`、`Lt`、`Lte`）过滤已选指标，`AnalyticsOrder` 按输出列排序；结果 `AnalyticsRows` 带每列的 `ColumnMeta`，`ColumnRole` 区分维度、指标与原生 SQL 的结果列。`RawQuery` 是原生只读 SQL，框架只按 `limit` 截断取回的行 | [search README 的原生只读 SQL](../plugins/search/README.md#原生只读-sql)，能力见 [能力](../plugins/search/README.md#能力) |
| AnonymousPaths、AnonymousRule（匿名路径） | 其他 plugin 挂载、必须匿名可达的路径：依赖 `AuthCapability` 的 plugin 在 `build` 里经 `AnonymousPaths` 的 `register(prefix)` 或 `register_exact(path)` 登记，`AuthPlugin::start` 把它们与 `auth.anonymous_paths` 合并后封存；`AnonymousRule` 是 `Prefix` 或 `Exact` 一条规则 | [auth README 的 token abilities 与授权上限](../plugins/auth/README.md#token-abilities-与授权上限)、[AUTH 签发与使用](AUTH.md#签发与使用) |
| App | 组合根：`App::new()` 链式登记路由、Task、Event、Resident 与 plugin，`run()` 启动整个进程，同一份代码在 `N=1` 与 `N>1` 下不变 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| App::health_check | 应用自己的就绪检查：`App::health_check(name, check)` 登记探测外部依赖的异步闭包，按 `health_checks.interval` 周期运行，连续失败 `health_checks.failure_threshold` 次后 `/readyz` 返回 503，一次成功即恢复；只摘流量，不关闭 admission。官方 plugin 的连接已有内置探测 | [配置教程的就绪检查](guide/08-config.md#就绪检查)，合同见 [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| App::provide、require_state（state） | 应用依赖的放入与读取：`App::new().provide(value)` 把值放进 per-App typed state，handler 用 `ctx.state::<T>()`（缺失为 `None`）或 `ctx.require_state::<T>()?`（缺失 500 `state_not_registered`）读取；只用于应用自己 provide 的值，官方 plugin 的句柄走访问器 | [SPEC 第 5.1 节](SPEC.md#51-http)、[NAMING 第 4 节](NAMING.md#4-ctx-访问器与扩展-trait) |
| AppCtx | handler 与 Task、Event、Resident 回调共用的应用上下文：读 state 与 config，经 `AsRef<AppCtx>` 得到各 plugin 的 ctx 访问器（`ctx.tasks()?`、`ctx.cache()?`），也是 `ctx.submit`、`ctx.emit` 的入口；`TaskCtx`、`ResidentCtx` 等上下文实现 `AsRef<AppCtx>`，但不带 HTTP 请求。`require_*`、`grants*`、授权判定与错误上报这些方法来自 prelude 匿名引入的 trait `AppCtxAccess`，对任何 `AsRef<AppCtx>` 生效；不用 `Deref` 是因为 Task 与 Resident 上下文没有 request，这些方法在那里明确返回错误而不是静默为空 | [SPEC 第 5.1 节](SPEC.md#51-http) |
| AppCtxCache、AppCtxTasks 等（ctx 扩展 trait） | 各 plugin 与 capability 给全部上下文加访问器的扩展 trait，命名是 `AppCtx` 加域名，blanket impl 对任何 `AsRef<AppCtx>` 生效，prelude 匿名引入：`AppCtxAuth`、`AppCtxAuthorization`（`ctx.authorization()?`）、`AppCtxCache`、`AppCtxCrypto`、`AppCtxDatabase`、`AppCtxEvent`（`ctx.emit`）、`AppCtxHttp`、`AppCtxI18n`、`AppCtxLivecell`、`AppCtxNotify`、`AppCtxObjectStore`、`AppCtxPresence`（在线查询）、`AppCtxPush`（`push` 与 `broadcast`）、`AppCtxRateLimiter`、`AppCtxRedis`、`AppCtxResidents`、`AppCtxSearch`、`AppCtxSession`、`AppCtxTasks`、`AppCtxTemplates`。没有安装对应 plugin 时访问器返回 500 `state_not_registered`，Task 与 Resident 的入口返回各自的 `Closed`。`AppCtxEventFanout` 是 capability 层只投递缺省与 `every_process` 订阅者的同步扇出，供不经 facade 的 host 使用；`WsExt` 给 `Ws` 补上类型化 Event 发送 | 每个 trait 的方法清单见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口)，命名规则见 [NAMING 第 4 节](NAMING.md#4-ctx-访问器与扩展-trait) |
| AppErr | HTTP 与跨能力调用共用的错误类型：`AppErr::new(status, message)` 加 `with_code`、`with_field_error`、`with_violation`、`with_retry_after`，实现 `IntoResponse` 与 `CallFailure`；不回显原文的 500 按结局选 `AppErr::internal`（结果未知）、`AppErr::wiring`（接线与用法错误）或 `AppErr::invariant`（服务端数据违反不变量）；字段错误的 422 响应见 `Valid` 条目 | [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应) |
| attempt | Task 的一次执行尝试，在重试与接管之间单调递增；旧 attempt 的结算不能覆盖当前执行 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| audit、#[audit]、Actor（审计列与软删除） | 每行由谁、何时创建、修改与软删除的九个审计列（`created_*`、`updated_*`、`deleted_*`），对应 Laravel 的 `SoftDeletes` 加 `created_by` 这类列：`seaorm-*` feature 下实体写 `#[kxed::audit]`，宏注入这九个字段，`ActiveModel` 的 insert 与 update 自动盖章，删除只经 `audit::soft_delete` 或 `audit::force_delete`，读未删除的行用 `audit::find_visible`。操作者是 `kxed::audit::Actor`，取当前请求 primary guard 的身份，Task 取提交者，没有身份时是 `system` 这类内部操作者，`within_actor` 可以改写 | [AUDIT](AUDIT.md)，实体写法见 [SeaORM plugin 的审计实体](../plugins/seaorm/README.md#审计实体) |
| AuthorizationService、AuthorizationError（authz） | `authz` feature 按 URL 路径与 HTTP method 裁决的策略服务：`AuthorizationPlugin` 每个 guard 建一份策略索引，不同用户体系的 subject、角色与策略互不相通，handler 用 `ctx.authorization()?` 取 `AuthorizationService` 自行判定，失败类型是 `AuthorizationError`；策略行的配置类型见「配置段类型」 | [authz README 的 HTTP graph 与 service](../plugins/authz/README.md#http-graph-与-service)，多用户体系见 [authz README](../plugins/authz/README.md#多用户体系) |
| AuthSessions、PasswordVerifier | `auth` feature 的两个句柄：`ctx.auth_sessions()?` 取默认 guard 的 `AuthSessions`，签发与撤销 token、cookie 登录，对应 Laravel 的 `Auth::login`；`ctx.password_verifier()?` 取 `PasswordVerifier`，生成与校验 Argon2id 密码哈希，对应 Laravel 的 `Hash`，登录用 `verify_and_upgrade`，结论是 `PasswordCheck`（`Invalid`、`Valid` 或带新哈希的 `Rehashed`），输入过长、哈希不可解析、校验并发占满或不可用时返回 `PasswordVerifyError` | [认证教程的生成密码哈希](guide/13-auth.md#生成密码哈希)，合同见 [AUTH 签发与使用](AUTH.md#签发与使用) |
| AuthStore、MemoryAuthStore、SqlAuthStore、SharedAuthStore（认证记录存储） | 可撤销 token 与 session 的存储：`AuthStore` 是存储 trait，`MemoryAuthStore` 存在进程内、撤销即删除，`SqlAuthStore` 存进 SQL 库并保留审计列 `AuthAudit`，`SharedAuthStore` 是装箱后可 clone 的包装。记录的读视图是 `AuthSessionInfo`（`AuthKind` 区分 `Token` 与 `Session`），签发结果是带明文 token 的 `IssuedToken`，签发选项 `LoginOptions` 带设备、abilities、期限与 `LoginPolicy`（`Concurrent`、`ReplaceDevice`、`ReplaceAll`），撤销范围是 `RevokeScope`（`All`、`Session`、`Device`、`Except`）；`AuthSessionValidator` 是应用的账户检查。失败类型是 `AuthError`，不可用时的原因类别 `UnavailableCause` 只进日志与指标 | [AUTH 存储与生命周期](AUTH.md#存储与生命周期)、[撤销与活动](AUTH.md#撤销与活动) |
| BatchProgress | Map 与 MapReduce 一批子任务的进度：`handle.progress().await?` 返回 `Option<BatchProgress>`，带 `total`、`succeeded`、`failed`、`cancelled` 等计数；Normal Task 与显式内存模式是 `None`。对应 Laravel `Bus::batch` 的进度 | [SPEC 第 7.3 节](SPEC.md#73-normalmap-和-mapreduce) |
| begin_drain、drain | 停机的两轮逆拓扑遍历。`begin_drain` 只停止接纳新工作，全部返回后才执行 `drain` 等已接纳工作收尾 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| begin_write | 连接上开业务事务的方法，由 prelude 匿名引入的 trait `BeginWrite` 提供：`ctx.db()?.begin_write().await?` 开出的事务交给 `.within(&txn)`，让 Task、Event 或通知与业务写入同提交。SQLite 上以 IMMEDIATE 开始：用 `begin()` 开的 deferred 事务先读后写时，Task 存储在中间提交过就会升级写锁失败，`.within` 得到 503，`begin_write` 没有这个问题；其他数据库等同 `begin()` | [Event 教程的与业务写入同提交](guide/07-events.md#与业务写入同提交) |
| Cache、run_exclusive、CacheLock、try_lock（cache 锁） | `cache` feature 的 `ctx.cache()?` 句柄；`run_exclusive(key, ttl, work)` 取到锁才运行 `work`，取不到返回 `Ok(None)`，是命令单实例的写法，对应 Laravel 的 `Cache::lock()->get(fn)`。底层原语 `try_lock(key, ttl)` 返回 `Some(CacheLock)`；锁不附 fencing token，Redis 后端才是全集群互斥。`CachePlugin::new()` 按 `cache.backend` 选进程内 `memory` 或共享 `redis` 后端，句柄方法失败时返回 `CacheError`，`CacheUsage` 是进程内后端的条目数与字节数 | [cache README 的 Cache 句柄](../plugins/cache/README.md#cache-句柄)，用法见 [运维命令教程的写一条命令](guide/09-commands.md#写一条命令) |
| CallFailure | 跨能力出站调用错误共用的分类 trait：`class()`、`may_have_executed()`、`code()`，分工见下方 [失败分类](#失败分类) | [SPEC 第 12.1 节](SPEC.md#121-跨能力调用一览) |
| CallRetry | 按 `class()` 重发一次调用的工具，`CallRetry::new(n).idempotent()` 声明调用幂等，`run` 返回成功的值或最后一次的错误，`run_counted` 另带调用次数，判定见 [失败分类](#失败分类) | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| capability 标记（AuthCapability 等） | 实现 `PluginCapability` 的零尺寸标记：plugin 在 `declare` 里用 `provide_capability::<T>()` 声明提供它，依赖方写 `require_capability::<T>()`，依赖图据此排序和报缺，例如 authz 依赖 `AuthCapability`。官方标记有 `AuthCapability`、`AuthorizationCapability`、`CacheCapability`、`DatabaseCapability`、`EventCapability`、`HttpClientCapability`、`I18nCapability`、`NotifyCapability`、`ObjectStoreCapability`、`RedisCapability`、`ResidentCapability`、`SearchCapability`、`SecurityCapability`、`SessionCapability`、`TemplatesCapability`；`DatabaseCapability` 另带启动时得出的数据库事实，见「DatabaseCapability、SqlDialect」 | [PLUGIN 第 3 节](PLUGIN.md#3-plugin-trait-的完整表面)、[第 7 节](PLUGIN.md#7-声明依赖) |
| Catalog、Locale、I18n（kxed-i18n） | Livecell 与 i18n plugin 共用的 Fluent 目录 crate：`Locale` 是规范化的 BCP 47 标签，`Catalog` 是按 locale 分组的 Fluent 目录，由 `CatalogBuilder` 逐份加入 FTL 源、语法错误或重复定义让构建失败，`I18n` 是带默认语言与可协商集合的目录，`ctx.i18n()?` 取得；`MessageArg` 是插值参数，`LocaleInputs` 是协商输入（cookie、账户偏好、`Accept-Language`），失败类型是 `I18nError` | [kxed-i18n README](../plugins/i18n/catalog/README.md)，HTTP 侧见 [i18n README](../plugins/i18n/README.md#写法) |
| channel（频道） | `App::channel(pattern, rule)` 登记的 topic 订阅规则：浏览器经 `kxed::net::channels()` 申请订阅，规则回调收 `ChannelCtx` 与 `ChannelParams`，返回 `true` 才放行，没有规则匹配的 topic 一律拒绝；规则只在订阅时判定，连接的身份每秒复查一次 | [WebSocket 的频道与浏览器客户端](guide/03-websocket.md#频道与浏览器客户端) |
| ClientIp | handler 参数 `ClientIp(ip)`（prelude 已引入），取发起请求的客户端地址，对应 Laravel 的 `$request->ip()`；`ctx.client_ip()` 返回同一地址的 `Option<IpAddr>`，按来源计数用 `ClientIp::bucket()` | [TLS 与 gRPC 的客户端 IP](guide/15-tls-grpc.md#客户端-ip)，规则见 [配置参考](CONFIGURATION.md) 的 `security.trusted_proxy.*` 两行 |
| Collection、PageQuery、CursorQuery | JSON 列表分页：参数写 `PageQuery`（`?page=&per_page=`）或 `CursorQuery`（`?after=&limit=`），返回 `Collection` 即 `{data, meta, links}`；越界是 400 `invalid_page`。SeaORM 查询以 `.paginate_json(..)` 或 `.cursor_json(..)` 收尾直接得到它，这两个方法来自 prelude 匿名引入的 trait `PaginateJson`，游标分页的排序列写成 1 到 8 列的数组，类型约束是 `SortColumns` | [JSON API 教程的列表分页](guide/19-api.md#列表分页)，字段见 [SPEC 第 1.1 节](SPEC.md#11-能力边界) |
| Command、#[command] | 应用自己的运维命令，对应 Laravel 的 artisan 命令：结构体写 `#[derive(Command)]` 与 `#[command(name = "orders charge create")]`，字段即命令行参数，`impl Command` 写 `run`；`offline`、`destructive`、`--force` 与 `usage_error` 的规则以主文档为准。`run` 返回 `Output`，facade 按 `--json` 渲染成表格、原文或 `Output::to_json` 的 JSON 文档；部分失败用 `Output::failed`，以 1 退出 | [运维命令教程的写一条命令](guide/09-commands.md#写一条命令)，合同见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| CommitUnknown | Task 提交时存储确认丢失，写入可能已生效。错误带 TaskId，HTTP 映射为 504，应查询或用原幂等键重提 | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| ConfigSection、ConfigLoader | `ConfigSection` 是一段类型化配置：结构体写 `#[derive(Deserialize, ConfigSection)]`，类型名去掉 `Config` 后缀就是 namespace（`ChatConfig` 读 `chat` 段），任何上下文用 `ctx.config::<T>()?` 读，对应 Laravel 的 `config/*.php`。`ConfigLoader` 决定配置从哪里来，经 `App::new().config(loader)` 替换，一次性构造不可变的 `ConfigRepository`，`get::<T>(path)` 读过的路径也算认领；加载或校验失败返回 `ConfigError` | [配置教程](guide/08-config.md#写代码)，来源顺序见 [来源与优先级](guide/08-config.md#来源与优先级)，失败时的退出码见 [配置预检](CONFIGURATION.md#配置预检) |
| Cookies | handler 参数：读请求 cookie，`add`、`add_signed`、`add_private` 写入，响应时变成 `Set-Cookie`；signed 与 private 用 `app.key` 签名或加密 | [crypto README](../crates/core/src/crypto/README.md) |
| CronMisfire、CronOverlap（misfire 与 overlap） | prelude 导出的两个 Cron 策略。misfire 管停机恢复后错过的触发：缺省 `Latest` 合并成最后一次，`CatchUp` 逐个补跑，`Skip` 全部跳过；overlap 管上一次 occurrence 还没结束、下一次又到期：缺省 `Allow` 照常触发，`Skip` 跳过这次，`Queue` 等上一次结束再按 misfire 处理。分别用 `.with_misfire(..)` 与 `.with_overlap(..)` 设置 | [Cron 教程的停机积压与重叠](guide/05-cron.md#停机积压与重叠) |
| CronSchedule、CronHandle、occurrence | schedule 是一条 Cron 计划：`App::cron`、`App::cron_named` 与 `declare_cron` 建的命名计划按名字对账，`schedule_cron` 建的内容计划由内容派生 `CronScheduleId`。`CronSchedule::parse("0 30 9 * * *")?` 解析表达式，设 misfire 与 overlap 时把它传给 `App::cron`，表达式与字符串都实现 `IntoCronSchedule`；`ctx.schedule_cron` 与 `ctx.declare_cron` 返回 `CronHandle<T>`，用 `id()`、`cancel()`（结论是 `CronCancelOutcome`）与 `occurrences(..)` 读和控制这条计划。occurrence 是计划在某个时刻的一次触发，每次创建一个独立 Task，`CronOccurrence` 带 `CronOccurrenceId` 与这条 Task 的句柄，翻页游标是 `CronOccurrenceCursor`；错过触发与防重叠的取值以主文档为准 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| CronScheduleInfo、CronSchedulePage、CronScheduleRow（计划列表与 Cron 错误） | `TaskService::cron_schedules` 每行一条仍会触发的计划（`CronScheduleInfo`），`cron_schedule_page` 按 id 跨声明翻页（`CronSchedulePage` 的 `CronScheduleRow`，含声明已删除的遗留计划）。Cron 操作各有错误类型：登记 `CronScheduleError`、查找 `CronLookupError`、读取 `CronReadError`、取消与控制 `CronControlError`、手动触发 `CronTriggerError`、启动对账 `CronReconcileError`；id 文本解析失败是 `ParseCronScheduleIdError` 与 `ParseCronOccurrenceIdError`，收 id 的方法共用 `IntoCronScheduleId` | [Cron 教程](guide/05-cron.md)，存储见 [Task 存储的持久 Cron](../capabilities/task/STORAGE.md#持久-cron) |
| crypto、signer | `ctx.crypto()?` 按用途加解密（`encrypt_json(purpose, ..)`、`decrypt_json(purpose, ..)`），`ctx.signer()?` 签发与校验签名 URL 和签名 token；路由上的 `require_signature()` 拒绝签名无效或过期的请求，403 `signature_invalid`。都用 `app.key`，没配置时 500 `app_key_missing` | [签名与 webhook 教程的加密与签名](guide/18-signing-webhooks.md#加密与签名)，格式与轮换见 [crypto README](../crates/core/src/crypto/README.md) |
| CurrentTenant、tenant_route | 可信租户：handler 参数 `CurrentTenant` 取 primary guard 身份的 `Identity::tenant()`，身份没有租户时 403 `tenant_required`；路由组上的 `tenant_route("tenant")` 要求路径参数与身份的租户一致，否则 403 `tenant_mismatch`。来源清单见 [SeaORM 的租户从哪里来](../plugins/seaorm/README.md#租户从哪里来) | [AUTH 的租户](AUTH.md#租户)，按租户读写数据库见 [`#[tenant]`](#tenant) |
| database_backend_unsupported | SeaORM 的 `DbErr::BackendNotSupported` 经 `?` 转成的 `AppErr` 的 code：所用 backend 不支持这个操作（例如 `dialect`、`audit::add_columns` 遇到 PostgreSQL、MySQL、SQLite 以外的 backend），语句没有发出，状态 500、分类 `Settled`，与 `Indeterminate` 的 500 `database_failed` 不同 | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| DatabaseCapability、SqlDialect、ErrorCause（数据库事实与错误原因） | `SeaOrmPlugin` 启动时从连接与配置得出的数据库事实 `DatabaseCapability`：handler 经 `ctx.db_dialect()?` 读方言 `SqlDialect`，命令经 `DatabaseCapability::require_shared` 判定库是不是进程内的；它同时是 capability 标记。`ErrorCause` 是 `DbErr` 可写进日志的原因，不含连接串与 SQL | [SeaORM plugin 的 State 与 lifecycle](../plugins/seaorm/README.md#state-与-lifecycle) |
| db_of、ctx.transaction、transaction_of、AsConnection | `seaorm-*` feature 的数据库入口：`ctx.db()?` 取 SeaORM 的 `DatabaseConnection`；`ctx.db_of("analytics")?` 取 `database.connections.<name>` 配置的第二个数据库，对应 Laravel 的 `DB::connection(..)`，全部具名连接池是 `NamedConnections`（`ctx.db_connections()?`）；`ctx.transaction(attempts, work)` 开事务并在死锁这类冲突时整段重放，`transaction_of` 对具名连接做同样的事 | [关系数据库的事务、第二个数据库与乐观锁](guide/16-database.md#事务第二个数据库与乐观锁)，入口清单见 [SeaORM plugin 的连接句柄](../plugins/seaorm/README.md#连接句柄) |
| Decision | `Policy::check` 的结论：`Allow` 放行，`Deny` 403 `forbidden`，`NotFound` 404 `not_found`（不让调用方知道对象存在），`Unavailable` 503 `authorization_unavailable`；布尔值经 `into()` 转成 `Allow` 或 `Deny` | [AUTH 的对象级授权](AUTH.md#对象级授权) |
| ErrorReporter、ErrorEvent | `App::report_errors(reporter)` 注册的错误上报：5xx、被兜住的 panic、最终失败的 Task 与失败的 Event 订阅者各产生一条 `ErrorEvent`，不带业务 message；业务自己处理掉的失败用 `ctx.report(&error)`，`dont_report` 按 code 过滤，`report_sample` 抽样 | [错误上报合同](../crates/core/src/report/README.md) |
| Event、#[event]、ctx.emit、#[on] | 进程内与跨进程的业务事件：结构体写 `#[event]`，`ctx.emit(event).await` 发布，订阅函数写 `#[on(E)]`（emit 所在进程执行一次）、`#[on(E, every_process)]`（每个进程各一次）或 `#[on(E, durable)]`（经持久 Task 至少一次）；Event 在 Livecell 里另有含义，见[多义词 event](#event)。默认 assembly 注册的 `EventPlugin` 发布 capability 层的 `EventService`，不经 facade 导出；`EncodedEvent` 是带 codec 与 CBOR 载荷、按需转成 JSON 的一条 Event，转 JSON 失败（codec 未登记、解码或编码失败）是 `EventJsonError` | [Event 教程](guide/07-events.md#三种订阅)、[SPEC 第 7.9 节](SPEC.md#79-event) |
| exclusive（互斥键）、ExclusivePolicy | `#[task(exclusive = "account:{account_id}")]` 或提交处 `.exclusive(key)`：同键的 Task 在全部进程上同一时刻至多执行一条，后来者排队，对应 Laravel 的 `WithoutOverlapping`。`ExclusivePolicy` 选后来者排队（`Queue`）还是直接取消（`Skip`），需要持久 Task 存储；一条 Task 的互斥键与处置方式合起来是 `Exclusive` | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组)，写法见 [后台任务的去重与并发限制](guide/04-tasks.md#去重与并发限制) |
| Expired | 持久 Task 终态记录过了 `tasks.results.ttl`、仍在宽限期内的状态。读成 410 `task_result_expired`，与从未存在或已回收的 404 区分 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| facade | crate `kxed`：默认 assembly 与便利再导出，不复制能力实现 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| Factory、TestDatabase | `testing` feature 下的测试数据工具，facade 路径 `kxed::plugins::seaorm::testing`：`Factory` 给一个实体定义缺省数据，`factory::<F>().count(n).create(&db)` 批量写入；`TestDatabase::create(&admin_url)` 在 PostgreSQL、MySQL 或 TiDB 上给每个测试建一个独立的库，值被丢弃时删库 | [SeaORM plugin 的测试数据](../plugins/seaorm/README.md#测试数据) |
| failed（失败钩子）、then、catch | `impl NormalTask` 里的 `async fn failed(self, ctx, failure)`：Task 结算为 `Failed` 或进入死信后至少运行一次，对应 Laravel Job 的 `failed()`；提交处 `.then(next)` 在成功后提交下一条，`.catch(fallback)` 接住链上任一条的失败，都需要持久 Task 存储 | [后台任务的失败钩子与任务链](guide/04-tasks.md#失败钩子与任务链) |
| fence | Resident 每次激活发放的 64 位单调 token，业务用它对外部存储做条件写，挡住前任 owner 的迟到写入 | [RESIDENT 第 3.2 节](RESIDENT.md#32-fence-的单调性) |
| FormPart、FilePart | `Multipart` extractor（`multipart` feature）逐个读出的表单 part：带 `filename` 的是 `FormPart::File(FilePart)`，按块读或经 `FilePartStore::store` 写进对象存储，得到带按内容判定 `mime` 的 `StoredFile`；其余是 `FormPart::Text`。大小、个数与类型由 `FileRule` 约束 | [multipart README](../crates/core/src/handler/multipart/README.md) |
| Found、FoundWithTrashed、RouteBinding | 路由模型绑定，对应 Laravel 的隐式路由模型绑定：handler 参数写 `Found(note): Found<note::Entity>`，按路径参数作主键取一行，查不到 404 `not_found`。实体实现 `RouteBinding` 才能绑定，要连软删除行一起取写 `FoundWithTrashed<E>`；绑定不做授权 | [关系数据库教程](guide/16-database.md#实体与迁移)，规则见 [SeaORM plugin 的路由模型绑定](../plugins/seaorm/README.md#路由模型绑定) |
| global_concurrency、rate、TaskRate | `#[task(rate = "60/1m", global_concurrency = 2)]`：共用 Task 存储的全部进程合计每个窗口至多开始 60 条、同时至多 2 条在执行，超限的留在队列里；`rate` 的取值类型是 `TaskRate`，需要持久 Task 存储。对应 Laravel 的 `RateLimited` 与 `Redis::funnel` | [后台任务的去重与并发限制](guide/04-tasks.md#去重与并发限制)，合同见 [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| Grants | 一个身份的角色与权限列表，由 `GuardAccess` 按身份返回，`ctx.grants()` 取 primary guard 的一份，再用 `require_role`、`require_permission`、`has_role`、`has_permission` 判定 | [AUTH 角色与权限](AUTH.md#角色与权限) |
| guard | 一套独立的用户体系，例如前台 `user` 与后台 `admin`，对应 Laravel 的 guard：各有自己的 AuthStore、validator 与角色来源，`Identity` 由 `(guard, subject)` 唯一确定。`AuthGuard::new(name)` 声明，名字类型是 `GuardName`，`auth.default_guard` 命名默认 guard，`auth.guard_paths` 按路径选 primary guard。`AuthGuards` 是已声明 guard 与其中启用认证记录的 `AuthSessions` 的集合，对应 sa-token 的多账号体系管理，`get(guard)` 取一个 guard 的 `AuthSessions`，`guard_for_path(path)` 按 `auth.guard_paths` 选 primary guard | [AUTH 多用户体系](AUTH.md#多用户体系) |
| GuardAccess | 应用为 guard 实现的角色与权限来源 trait，按身份返回 `Grants`，对应 sa-token 的 `StpInterface`；`AuthPlugin::with_access` 与 `AuthGuard::with_access` 注册，没有注册来源的 guard 没有任何角色与权限 | [AUTH 角色与权限](AUTH.md#角色与权限) |
| GuardNameError | `kxed::identity::GuardNameError`：guard 名不合 `GuardName` 规则时的错误。构造绑定 guard 的对象（`AuthGuard::new`、`TwoFactorLogin::new`、`TotpSetup::new`、`FlyAccounts::with_guard`）返回它，`?` 在 plugin 构造里转成 `PluginError`，在 handler 里转成 `AppErr`（500）；Livecell 的 `Viewer::with_guard` 不校验 | [AUTH 多用户体系](AUTH.md#多用户体系) |
| HttpClient、HttpFake | `http-client` feature 的出站 HTTP，`HttpClientPlugin::new()` 装配，在 handler、Task 与 durable 订阅里用 `ctx.http()?` 取 `HttpClient`：`post(url)` 这类方法得到请求 builder `HttpRequest`，`send` 返回读完回包的 `HttpResponse`；一次调用失败返回 `HttpClientError`，它的 `Display` 带方法、host 与 path，转成 `AppErr` 后只回固定文案。`HttpFake` 是测试替身，按方法与 URL 回 `FakeResponse`（回包、连接失败或超时），收到的请求记成 `RecordedRequest`。SSRF 防护见 [重定向与 SSRF](../plugins/http-client/README.md#重定向与-ssrf) | [JSON API 教程的调用第三方 HTTP API](guide/19-api.md#调用第三方-http-api)，分类表见 [http-client README](../plugins/http-client/README.md#失败分类与状态码) |
| I18nPlugin、RequestLanguage、AppCtxI18n、LanguageSetup | `i18n` feature 的 HTTP 多语言文案，对应 Laravel 的 `lang/`：`I18nPlugin` 读 `i18n.dir` 下的 `<locale>/*.ftl`，handler 参数 `RequestLanguage` 协商语言后取文案，`switch_cookie` 给出切换语言的 `LocaleCookie`，没有请求的上下文用 `ctx.i18n()?`（`AppCtxI18n`）；目录类型见「Catalog、Locale、I18n」。`i18n.default_locale` 与 `i18n.supported` 是应用唯一的语言清单，Livecell 页面读同一份，见「界面语言」条目 | [HTTP 扩展的多语言文案](guide/14-http-extras.md#多语言文案)，配置见 [i18n README](../plugins/i18n/README.md#配置) |
| idempotency key | Task 提交时的幂等键。同一声明、同一 key、同一内容在保留期内复用已有 Task，内容不同返回 `IdempotencyConflict` | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| Identity（认证身份） | `kxed::identity::Identity`：认证 plugin 在一次请求或 WebSocket upgrade 上认证出的身份，含 guard、subject、可选 tenant 与 metadata。必须登录时用 `ctx.require_identity().await?`，`ctx.identity()` 只读准入时的快照；交给 Task 时转成 [`TaskIdentity`](#后端能力) | [上手教程的上下文的方法](guide/02-http.md#上下文的方法)，认证见 [AUTH](AUTH.md) |
| Indeterminate | 结果未知：请求已交出，对端可能已经执行，例如 `task_commit_unknown`、`*_timeout`、`*_interrupted`、`push_unconfirmed`、没有记录分类的 500。只在调用幂等时重发 | [失败分类](#失败分类) |
| Json、Query、Form、Path（extractor） | prelude 导出的 handler 参数，包着 axum 的同名 extractor：解析失败与 `Valid<..>` 一样返回带 `error` 码的 JSON `AppErr`（`invalid_json`、`invalid_query`、`invalid_form`、`invalid_path`），不回 axum 的纯文本拒绝；`Option<Path<T>>` 在路由没有路径参数时是 `None` | [上手教程的路由与错误写法](guide/02-http.md#路由与错误写法)，错误码见 [NAMING 第 6 节](NAMING.md#6-错误码) |
| key（Task） | Task 里的 key 分两类：声明的 wire 键（`TaskSpec::KEY`，见第三节「wire 键」），与调用方给的字符串键（幂等键 `.key`、唯一键 `.unique`、互斥键 `.exclusive`、`ChildKey` 与亲和 key）。两类互不相关，各种字符串键的区别见[多义词](#key) | [SPEC 第 7.1 节](SPEC.md#71-封闭类型和声明) |
| kind（Event） | WebSocket JSON 信封的 `kind` 字段，取 Event 的 `name`；同一个名字也是跨进程投递的声明名。`kind` 的其他含义见[多义词](#kind) | [SPEC 第 7.9 节](SPEC.md#79-event) |
| kind（wire 与 Task 存储） | 除 Event 的 `kind` 外还有两种：Fabric 帧头的 wire kind，`0..=32` 是框架保留段，全部 `#[dispatch]` 共用 33；Task 存储记录的 `kind` 列，存的是声明的 64 位 wire 键（见第三节「wire 键」），必须大于 31。两者都不由业务填写 | [Fabric 传输](FABRIC-TRANSPORT.md#哪些流量跨执行面)、[Task 存储协议](../capabilities/task/STORAGE.md) |
| #[kxed::main] | 进程入口属性，标在 `async fn main() -> kxed::Result<()>` 上：自建多线程 Tokio runtime，记下命令行，`run()` 据此启动服务或分发一条运维命令 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| layer（中间件） | `Router::layer(..)` 挂上的 tower 或 axum 中间件，包住所在的整个范围：顶层包住全部业务 HTTP 路由，`group` 里包住这一组，`get(h).layer(..)` 只包这一条；都不经过未匹配的请求、`fallback`、plugin 路由与 WebSocket。`require_role` 与 `require_permission` 是按角色、权限放行的 layer | [上手教程的路由分组与局部中间件](guide/02-http.md#路由分组与局部中间件) |
| lock_version、database_version_conflict | 乐观锁：实体写 `#[kxed::lock_version]` 并带 `lock_version: i64` 列，更新用宏生成的 `update_checked`；版本不符或行已删除时 409 `database_version_conflict`、不写入。Laravel 没有内置对应 | [关系数据库的事务、第二个数据库与乐观锁](guide/16-database.md#事务第二个数据库与乐观锁)，合同见 [SeaORM plugin 的乐观锁](../plugins/seaorm/README.md#乐观锁) |
| login page（登录页，未登录跳转） | 一个 guard 的未登录页面导航去处，对应 Laravel `auth` 中间件的 `redirectTo`：应用写 `AuthPlugin::with_login_page(login)` 或 `AuthGuard::with_login_page(login)`，登录后 `AuthSessions::take_intended` 取回原页，对应 Laravel 的 `redirect()->intended()` | [auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转)、[AUTH 的签发与使用](AUTH.md#签发与使用) |
| Lost | Task 终态之一：执行者消失且无法恢复，或接管次数超过上限 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| Maintenance（维护模式） | `./app down` 开启、`./app up` 结束的停服状态，业务路由与 WebSocket upgrade 回 503 `maintenance`，运维端点、Task 与 Cron 照常，对应 Laravel 的 `php artisan down`；类型在 `kxed::maintenance`。状态存在 Task 存储的控制行里，`TaskService::maintenance_updates` 发布 `MaintenanceSnapshot`（`Unloaded` 或 `Loaded`），bypass 密钥或提示文案不合规时返回 `MaintenanceError` | [维护模式](../crates/kxed/src/protocol/http/maintenance/README.md)，命令见 [内建命令](guide/09-commands.md#内建命令) |
| MapReport、MapChildOutcome、ChildOutcomeOf（Map 结局） | `MapTask` 的输出固定是 `MapReport`，按子任务结局计数（`accepted`、`succeeded`、`failed` 等）；`MapReduceTask` 的 reduce 收到每个子任务的 `MapChildOutcome`（`child_key`、`attempts` 与 `TaskOutcome`），`ChildOutcomeOf<C>` 是按子任务类型 `C` 写出的同一类型。拆分阶段重复的 `ChildKey` 或图已封存时返回 `MapEmitError` | [SPEC 第 7.3 节](SPEC.md#73-normalmap-和-mapreduce) |
| name（跨进程名字） | `#[task]`、`#[event]`、`#[dispatch]`、`#[resident]`、`#[handles]` 与 `#[on(E, durable)]` 共用的参数，进程之间与存储里按它认出声明；缺省值、重名与改名规则只在主文档维护 | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| NormalTask | 一条普通后台任务，对应 Laravel 的 Job：输入结构体写 `#[task]` 标在 `impl NormalTask for T` 上，`async fn run(self, ctx: &TaskCtx)` 的返回类型决定 Task 的输出与错误类型，可选 `failed` 钩子；拆子任务的 Task 改写 `MapTask` 或 `MapReduceTask`；kxed-task 里 object-safe trait 方法共用的装箱 future 别名是 `TaskFuture` | [后台任务教程](guide/04-tasks.md#写代码)，合同见 [SPEC 第 7.3 节](SPEC.md#73-normalmap-和-mapreduce) |
| NotExecuted | 确定没有执行：目标拒绝、容量满、停机或未送达，HTTP 一律 503，可以退避重发 | [失败分类](#失败分类) |
| notify（通知 plugin） | `notify` feature 的通知：实现 `Notification` trait 的类型声明走站内信、在线推送或两者，`ctx.notify(&Recipient, n)` 发送，`.within(&txn)` 随业务事务提交或回滚；站内信用 `ctx.notifications(&to)` 读，在线推送经 outbox 与后台 relay 投递，失败进死信。`NotifyPlugin` 在 SeaORM 连接上提供 `NotifyStore` 并托管 outbox relay `NotifyRelay`，三张表由应用 Migrator 用 `NotifyStore::migrations` 建立；`Channels::new().database().push()` 选通道，`ctx.notify(..)` 返回的 `Notify` 在 `.await` 时才写入，`Notifications` 是一个收件人的站内信、每条是 `DatabaseNotification`；`NotifyStore::status` 按通道给出积压 `ChannelStatus`，`notify recipient update` 改写旧收件人行的结果是 `RecipientUpdate`，失败类型是 `NotifyError`。与 Resident 和 Livecell 的 `notify` 同名不同义，见[多义词](#notify) | [通知教程](guide/17-notifications.md)，合同见 [notify README](../plugins/notify/README.md) |
| ObjectStorePlugin、ObjectStoreClient（对象存储） | `object-store` feature 的对象存储：`ObjectStorePlugin` 在 start 时按 `object_store.s3.*` 或 `object_store.local.root` 建出 `ObjectStoreClient` 放进 AppState，ready 时列举一次根目录确认可用；handler 用 `ctx.object_store()?` 读写，对象路径是 `ObjectPath`，`list` 的一页是 `ObjectPage`，分段读写用 `reader(path)` 与 `writer(path)` 得到的 `ObjectReader` 与 `ObjectWriter`，失败类型是 `ObjectStoreError` | [object-store README](../plugins/object-store/README.md#用法)，分段读写见 [分段读写](../plugins/object-store/README.md#分段读写) |
| on_conflict_update | `#[tenant]` 实体的租户版 upsert：`Entity::insert(&ctx, model)?.on_conflict_update(target, columns)?`，冲突行属于别的租户时不写入：PostgreSQL 与 SQLite 上 DO UPDATE 带租户条件，MySQL 与 TiDB 的 ON DUPLICATE KEY UPDATE 每个更新列按冲突行的租户用 `CASE` 取值，属于别的租户时写回原值。对应 Laravel 的 `upsert` | [SeaORM 的读写规则](../plugins/seaorm/README.md#读写规则)，各后端的结局见 [冲突结局](../plugins/seaorm/README.md#冲突结局) |
| OpenApiPlugin、Router::api | `openapi` feature 的接口文档：handler 上写 `#[utoipa::path]`，路由表写 `router.api(routes!(handler))`，一次登记同时挂路由、进 OpenAPI 3.1 文档；注册 `OpenApiPlugin::new()` 后文档在 `openapi.path`（缺省 `/openapi.json`），plugin 从 facade 放进 AppState 的 `RouteDocs`（经 `Router::api` 登记的路由与 schema）生成它。对应 Laravel 的 Scramble 或 L5-Swagger | [JSON API 教程的 OpenAPI 文档](guide/19-api.md#openapi-文档)，合同见 [openapi README](../plugins/openapi/README.md) |
| Plugin | 实现 `kxed_core::plugin::Plugin` 的组件：注册期 `declare`，再经 `build`、`start`、`ready`、`begin_drain`、`drain`、`shutdown` 进入统一生命周期，共用三种上下文 `PluginBuild`、`PluginRun`、`PluginStop` | [PLUGIN 第 3 节](PLUGIN.md#3-plugin-trait-的完整表面) |
| Policy（对象级授权） | `kxed::access::Policy<R>`：一种资源类型的授权规则，对应 Laravel 的 Policy，`check(who, grants, action, resource)` 返回 `Decision`，在 `App::policy::<R>(policy)` 登记，handler 用 `ctx.authorize(action, &resource).await?` 判定。与 authz 按路径配置的 policy 同名不同义，见[多义词](#policy) | [认证的对象级授权](guide/13-auth.md#对象级授权)，合同见 [AUTH](AUTH.md#对象级授权) |
| Presence | 框架的在线登记 capability，有两层：uid 到 WebSocket 连接位置的跨进程登记，`Ws::bind(uid)` 登记、`unbind()` 撤销，`push(uid, event)` 据此找到 uid 所在进程上的全部连接，`is_online`、`topic_members` 读它；topic 成员跟踪见下一条 presence channel。默认 assembly 注册的 `PresencePlugin` 持有本进程的 `PresenceRuntime`（连接表与 Fabric presence 表副本），对外发布只读查询的 `PresenceService`；启动与停机失败分别是 `PresenceStartError` 与 `PresenceShutdownError` | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast)，查询见 [kxed-presence 的在线查询](../capabilities/presence/README.md#在线查询) |
| presence channel、presence_diff、topic_presence | 第一段是 `presence` 的 topic，对应 Laravel 的 presence channel：订阅者收到全量 `presence_state`，之后每次加入与离开收到一帧 `presence_diff`；handler 用 `ctx.topic_presence(topic, limit)?` 读出 `TopicPresence`，每个成员是一个 `PresenceMember`（同一 uid 的多条连接合并为一个），一批变化是 `PresenceDiff`（先应用 `leaves` 再应用 `joins`）；宿主经 `TopicPresenceListener` 接收变化并转成客户端帧。多进程下的最终一致见 [SCALING](SCALING.md#跨进程才出现的结局) | [WebSocket 的 presence channel](guide/03-websocket.md#presence-channel)，多进程语义见 [kxed-presence 的成员跟踪](../capabilities/presence/README.md#成员跟踪) |
| presence_state（重同步） | presence channel 的全量成员帧：订阅成功后先收到一帧；之后连接的发送队列收不下 `presence_diff`、一个 diff 超过 256KiB，或本进程待投递的变化积压超过 16384 条时，框架改发一帧 `presence_state` 纠正成员表，连接不断开。客户端收到时整体替换成员表。对应 Phoenix Presence 的同名帧 | [WebSocket 的 presence channel](guide/03-websocket.md#presence-channel)，积压与重同步见 [kxed-presence 的成员跟踪](../capabilities/presence/README.md#成员跟踪) |
| RateLimiter、RateQuota | `SecurityPlugin` 发布的 handler 内限流：配额写成 `static` 的 `RateQuota::per_minute(name, 次数, burst)` 这类常量，`ctx.rate_limiter()?.check(&quota, key).await?` 按 key（通常是已认证的 subject）计数，超限 429 `rate_limited`；计数后端与 `security.rate_limit.backend` 相同。`peek` 与 `hit` 之后的额度是 `RateStatus`，`check` 的失败 `RateLimitError` 分超出额度的 `Limited { retry_after }` 与计数后端不可用的 `Unavailable`，配额参数不合法是 `RateQuotaError` | [HTTP 扩展的按账户限流](guide/14-http-extras.md#按账户限流)，规则见 [Security README](../plugins/security/README.md#handler-内按主体限流) |
| recent_auth、require_recent_auth（确认密码） | `auth` feature 的密码确认，对应 Laravel 的 `password.confirm`：确认入口用 `ctx.recent_auth()?.confirm(..)` 重新校验密码（入口类型 `RecentAuth`），敏感路由挂 `require_recent_auth(max_age)`，它返回 layer `RequireRecentAuth`，包住的 service 是 `RequireRecentAuthService`；没有近期确认时 403 `auth_password_confirmation_required` | [认证教程的确认密码](guide/13-auth.md#确认密码与两步验证设置)，写法见 [auth README 的确认密码](../plugins/auth/README.md#确认密码) |
| RedisError、redis_error_of | `redis` feature 下一次 Redis 命令失败对重发的含义（连接池见 RedisPlugin 条目）：`Unavailable` 确定没执行，`Indeterminate` 可能已执行，`Rejected` 命令或参数不合法，`NotFound` 回包是 nil。handler 里写 `.map_err(redis_error_of)?` 转成 `AppErr`，Task 与 Resident 的错误类型可以直接包 `RedisError` | [Redis plugin README 的在 handler 里执行命令](../plugins/redis/README.md#在-handler-里执行命令) |
| RedisPlugin、AppCtxRedis、RedisPool | `redis` feature 的共享 Redis 连接池 plugin：`redis.url` 非空时建出 fred 的连接池 `RedisPool`，`ctx.redis()?`（`AppCtxRedis`）取得，在 handler 里直接执行命令；cache、session 与限流的 `redis` 后端都用这个连接池。命令失败见 RedisError 条目 | [Redis plugin README](../plugins/redis/README.md#state-与-lifecycle)，命令写法见 [在 handler 里执行命令](../plugins/redis/README.md#在-handler-里执行命令) |
| Reject | 一次投递没有被接纳的原因，目标 handler 未执行。`Ws::send_text` 直接返回它，`EmitError`、`PushError` 与 `BroadcastError` 的 `Rejected` 内层带它；`push` 遇到离线用户返回 `Ok(false)`，不是 `NoRoute`。`Busy`、`Closed`、`PeerDead` 可以重发，转成 503；`NoRoute` 404、`TooLarge` 413、`Encode` 500 不可重发；类型在 `kxed::error::Reject` | [上手教程的路由与错误写法](guide/02-http.md#路由与错误写法)，语义见 [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| replay_key、Cache::once | 入站 webhook 的重放去重：`VerifiedWebhook::replay_key()` 只由签名覆盖的内容算出，原样重放得到同一个键；`cache` feature 的 `ctx.cache()?.once(&hook, ..)` 第一次见到时运行处理并返回 `Some`，重放返回 `None`。N>1 时 cache 用 Redis 后端才是全集群去重 | [签名与 webhook 教程的接收 webhook](guide/18-signing-webhooks.md#接收-webhook)，键的算法见 [crypto README](../crates/core/src/crypto/README.md#webhook) |
| RequestContext | `kxed::http::RequestContext`：一次请求的上下文，带认证 plugin 写入的 `IdentitySet`；`identity()` 返回 primary guard 的身份，`identity_of(guard)` 取指定 guard，`is_identity_unavailable_of(guard)` 区分身份缺席（认证存储不可用）与未登录 | [AUTH 的身份合同](AUTH.md#身份合同) |
| Resident、ResidentCtx | 进程集合上的有状态长期实体：每个 `(NAME, ResidentId)` 至多在一个进程上激活，调用严格串行；每种消息写一个带 `#[handles]` 的 `impl Handles<M>`。`ResidentCtx` 给出本实体的 `id()` 与本次激活的 `fence()`，`stop()` 与 `supersede()` 结束这次激活，`ownership()` 给出归属失效信号 `OwnershipToken`，`deactivate` 收到停用原因 `DeactivateReason`。调用方用 `ctx.resident::<R>(id)`（`AppCtxResidents`）取 `ResidentRef<R>`，`call` 返回 `ResidentCallFuture`、`notify` 返回 `ResidentNotifyFuture`；取句柄本身不会失败，id 非法或没有安装 `ResidentPlugin` 时在调用时分别返回 `InvalidId`（id 校验原因是 `ResidentIdError`）与 `Closed` | [RESIDENT](RESIDENT.md)，写法见 [Resident 教程](guide/06-residents.md#写代码) |
| ResidentService、ResidentPlugin（Resident 运行期） | 默认 assembly 注册的 `ResidentPlugin` 发布本机 Resident 运行期 `ResidentService`，测试可以直接持有它并用 `ResidentService::resident` 构造 `ResidentRef`；`ResidentCtx` 与本地 service 调用路径上的错误是 `ResidentError`，`PlacementWatch` 只暴露放置视图的 epoch，变了就该重新检查归属 | [RESIDENT 第 1 节](RESIDENT.md#1-公开面与边界)、[第 3.3 节](RESIDENT.md#33-归属失效信号) |
| Result dispatch、DispatchError | `#[dispatch]` 标注的一次请求响应函数，在具备执行资格的进程上执行并等待结果，不创建 TaskId。函数自己的 `Err(E)` 原样返回；选路、传输、编解码与超时这类框架失败是 `DispatchError`（`Unavailable`、`NoExecutor`、`Timeout` 等），`E` 要实现 `From<DispatchError>` | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch)，错误写法见 [dispatch 教程](guide/11-dispatch.md) |
| RouteGroup | `kxed::http::RouteGroup`：`router.group(prefix, \|group\| ..)` 的闭包拿到的路由表，登记路由的写法与顶层 `Router` 相同，路径接在前缀之后，`layer` 只包这一组；`map_axum`、`merge_axum` 与 `fallback` 只在顶层 | [上手教程的路由分组与局部中间件](guide/02-http.md#路由分组与局部中间件) |
| Router | `kxed::http::Router`：`App::routes` 的闭包拿到的路由表，用 `get`、`post` 等登记 handler，`group` 开路径前缀与局部 `layer`，`axum_router` 挂入现成的 axum 路由 | [上手教程的路由分组与局部中间件](guide/02-http.md#路由分组与局部中间件) |
| SeaOrmAccounts、with_accounts（账户表） | `auth` 加任一 `seaorm-*` 时 `AuthPlugin::new().with_accounts()` 在 `SeaOrmPlugin` 的库上建 `kxed_users` 与恢复码表，对应 Laravel Fortify 的 users 表；handler、seeder 与命令用 `ctx.accounts()?` 取 `SeaOrmAccounts`。Fly 后台的账户是另一张表，由 `SeaOrmAccountService` 管理 | [JSON API 教程的用户账户与登录](guide/19-api.md#用户账户与登录)，合同见 [auth README 的 SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表) |
| SeaOrmMigrations、MigrationLock（业务表迁移） | `SeaOrmPlugin::migrate::<M>(lock)` 登记的迁移在 start 时作为 state `SeaOrmMigrations` 发布，服务进程与命令进程都有，`status` 逐个给出 `MigrationState`（迁移名与是否已执行），`up`、`down`、`reset`、`fresh` 与启动时的自动迁移共用一把全集群一致的 `MigrationLock`；`SerializedMigration` 是持有这把锁的事务，`down` 与 `reset` 失败返回 `RollbackError` | [SeaORM plugin 的业务表迁移](../plugins/seaorm/README.md#业务表迁移)，命令见 [迁移与演示数据教程](guide/20-migrations.md) |
| Searchable | `search` feature 里 SeaORM 实体实现的 trait：`schema()` 声明可搜索、过滤、排序与聚合的字段，`document()` 给出写进索引的文档。检索由引擎返回有序 key，再按主键回业务表取行；每个请求都带 `Scope` 表达租户与可见性 | [search README 的接入](../plugins/search/README.md#接入) |
| SearchEngine、AnalyticsEngine、IndexWriter（search 引擎） | search 引擎实现的能力 trait：`Engine` 是公共部分，`SearchEngine` 是检索面（返回有序 key，由 `hydrate` 回表），`AnalyticsEngine` 是分析面（直接返回聚合行），`IndexWriter` 是可写索引，只由要从业务库同步数据的引擎实现，`EngineCapabilities` 声明相关度、原生 SQL 与批量大小等能力。一条写入是 `IndexOperation`（`Upsert` 或 `Delete`，带单调版本），结果是 `OperationOutcome`（`Ignored` 表示版本不高于已存版本）。实现有 `DatabaseEngine`、`MemoryEngine`、`ElasticsearchEngine`、`OpenSearchEngine`（共用 `ElasticsearchOptions` 与 `OpenSearchOptions`、认证 `ClusterAuth`、写后可见性 `Refresh`）、`ClickHouseEngine`（`ClickHouseOptions`）、`MeilisearchEngine`、`TypesenseEngine` 与只读的 `LakeEngine`（索引映射 `LakeTable`，文本条件按 `TextMatch` 执行）；`ConfiguredSearchEngine` 是按 `search.engine` 选出的那一个 | [search README 的引擎](../plugins/search/README.md#引擎)，能力见 [能力](../plugins/search/README.md#能力) |
| SearchPlugin、Search（search 句柄） | `SearchPlugin` 在 SeaORM 连接上提供 `Search` 句柄，用 `ctx.search()?` 取；可用的方法由引擎实现的能力 trait 在编译期决定，只读引擎没有 `sync`。外部引擎不可达时不影响 readiness，调用返回 `SearchError::Unavailable`；未给 limit 时的缺省与上限是 `SearchLimits`。索引的字段合同是 `IndexSchema`，字段类型是 `FieldType` | [search README](../plugins/search/README.md#接入)，错误见 [错误](../plugins/search/README.md#错误) |
| SearchRequest、SearchHits、SearchPage（检索请求与结果） | 一次检索：`SearchRequest` 带文本、按 AND 组合的 `Filter`（`Eq`、`In`、`Range`，取值是 `FilterValue`）、`Sort`（`SortOrder` 是 `Asc` 或 `Desc`）与分页，引擎返回有序 key 的 `SearchHits`，总数是 `Total`（`Exact`、`AtLeast` 或 `Unknown`）；`hydrate` 回表后得到 `Hydrated`，其中 `stale` 是引擎返回了、库里已不存在或不可见的 key 数，一页业务行是 `SearchPage` | [search README 的接入](../plugins/search/README.md#接入) |
| SecretString、ExposeSecret | 密码、token 与密钥的类型，从 `kxed::config` 引入：能直接从 JSON 与配置反序列化，`Debug` 与报错只显示 `<redacted>`；取值调用 `expose_secret()`，`ExposeSecret` 经 `kxed::prelude` 引入。请求体的密码字段与配置里的密钥用同一个类型 | [认证与授权教程](guide/13-auth.md)，配置里的脱敏见 [配置预检](CONFIGURATION.md#配置预检) |
| Seeder | 演示与开发数据：实现 `Seeder::run(seed)`，参数 `Seed` 是这一次播种的上下文，用 `seed.db().await?` 取本次运行的写事务，注册时写 `SeaOrmPlugin::new().seed::<DemoSeeder>()`，登记的全部 seeder 在 start 时作为 state `Seeders` 发布；`./app db seed` 按登记顺序执行，任一失败整体回滚。服务进程启动时不执行 | [迁移与演示数据教程的演示数据](guide/20-migrations.md#演示数据)，规则见 [SeaORM plugin 的 Seeder](../plugins/seaorm/README.md#seeder) |
| Session、SessionPlugin（cookie session） | `session` feature 的 HTTP cookie session：`SessionPlugin::new()` 装配，后端由 `session.backend` 选 `memory`、`redis` 或 `database`，handler 读写会话数据并取同步器令牌 `CsrfToken`；它不是 auth 的认证会话，也不是 Livecell 的页面会话，见[多义词 session](#session)。三个后端分别是 `MemorySessionStore`、`RedisSessionStore` 与 `SqlSessionStore`（多进程共用一张表，`migrate` 建表），backend 存取用的键是 `SessionKey`，即 cookie 里 session id 的 SHA-256 摘要，文本解析失败是 `ParseSessionKeyError`。读写失败是 `SessionError`，`?` 直接转成 `AppErr`；脚本发起的写请求挂 `RequireCsrfHeader` 要求 `X-CSRF-Token` 头，CSRF 失败是 `CsrfError`（`Rejected` 403、`Unavailable` 503）；长连接用 `ctx.session_reader()?` 的 `SessionReader` 从当前存储确认会话仍然有效 | [kxed-plugin-session](../plugins/session/README.md)、[SPEC 第 5.1 节](SPEC.md#51-http) |
| SessionBackend、SessionRecords（session 存储接口） | 自写 session 后端的字节级接口：实现 `SessionBackend`（方法写成 `async fn`，收 `SessionKey`），`SessionRecords` 把它适配成 tower-sessions 的 `SessionStore`，负责编码、大小门禁、匿名存活上限与期限；读出的是 `LoadedRecord`，写入的是已编码的 `StoredRecord`，`SessionClass` 把已登录与匿名记录分池计容量。`SessionStore` 与 `Expiry` 是 tower-sessions 的再导出 | [kxed-plugin-session 的 Record 与 memory 边界](../plugins/session/README.md#record-与-memory-边界)、[已登录与匿名 record](../plugins/session/README.md#已登录与匿名-record) |
| Settled | 结局已定，原样重发得到同样结果，例如 4xx 业务拒绝、`resident_invalid_id`、结果编解码失败。任何重试都不重发 | [失败分类](#失败分类) |
| Sse | `kxed::http::sse::Sse`：Server-Sent Events 响应，`Sse::new(&ctx, stream)` 包一个事件流，`Sse::from_topic(&ctx, topic)` 订阅 topic 广播；进入 drain 时先发 `kxed.drain` 帧再结束，占 `server.connections.max` 名额 | [SPEC 的 Server-Sent Events 与长响应](SPEC.md#server-sent-events-与长响应) |
| TaskAffinity | Task 的放置亲和：`ctx.submit(t).affinity(TaskAffinity::new(R::NAME, key)?)` 按与 Resident 相同的 HRW 判据选进程，同一个 key 的 Task 与同名 Resident 实体落在同一进程；放置面 degraded 时退回普通执行路由 | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| TaskCtx、MapCtx、ReduceCtx、CancellationToken（Task 上下文） | Task 执行时的上下文：`TaskCtx` 给出 `origin()`（来历 `TaskOrigin`：`Instance`、`Cron` 或 `Failed`）、`delivery_key()` 与取消状态，`MapCtx` 在拆分阶段 `emit_child` 并 `seal`，`ReduceCtx` 逐个读回子任务结局。`CancellationToken` 是可克隆的取消信号，提交处 `.cancellation(token)` 把它接到这次提交上 | [SPEC 第 7.3 节](SPEC.md#73-normalmap-和-mapreduce)、[第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| TaskHandle、Submit、TaskStatus、TaskOutcome | `ctx.submit(task)` 返回提交 future `Submit`，链式设置选项后 `.await` 才接纳，得到 `TaskHandle<T>`：`id()` 是可放进 JSON 响应的 `TaskId`，`status()` 读当前状态 `TaskStatus`（`Queued`、`Running`、`Succeeded`、`Failed`、`Dead` 等，JSON 写成 snake_case），`output()` 等到终态取 `run` 的输出，`outcome()` 取完整结局 `TaskOutcome`（`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`，读回结果的别名是 `TaskResult`），`cancel()` 请求取消、结论是 `CancelOutcome`（`Cancelled` 或已太迟的 `TooLate`）；drop 句柄不取消 Task | [后台任务的提交与结果](guide/04-tasks.md#提交与结果)，合同见 [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| TaskIdentity | `kxed::identity::TaskIdentity`：handler 用 `identity.for_task()` 得到的发起人身份，去掉认证会话与到期时刻，可序列化后放进 Task 与 Resident 的 payload，执行时 `ctx.authorize_as(&self.who, ..)` 代发起人判定，不复查登出与撤销 | [认证教程的对象级授权](guide/13-auth.md#对象级授权) |
| TaskInfo、TaskBacklog、DeadCensus（Task 运维查询） | `TaskService` 不需要 Task 类型的读取结论：`inspect_any(id)` 返回 `TaskInfo`，`TaskBacklog` 是持久存储里一个声明未结束的记录数，`dead_census` 按声明给出保留期内的死信条数 `DeadCensus`；`task show` 输出前者，`task list` 按声明列出积压 | [Task 存储的 TaskService 接入](../capabilities/task/STORAGE.md#taskservice-接入)，命令见 [运维命令教程](guide/09-commands.md#内建命令) |
| TaskLookupError、TaskStatusError、ResultReadError、TaskControlError（读回与控制的错误） | 按 id 找 Task 是 `TaskLookupError`（`InvalidId`、`NotFound`、`OwnerUnavailable`、`Storage` 等），读状态是 `TaskStatusError`，读结果是 `ResultReadError`（含保留期已过的 `ResultExpired` 与 `Codec`），取消与控制面是 `TaskControlError`（`Timeout`、`OwnerUnavailable`、`Closed` 等），装配 `TaskService` 失败是 `TaskServiceError`；收 id 的方法共用 `IntoTaskId`（`TaskId` 或它的文本），文本解析失败是 `ParseTaskIdError`，`ChildKey` 为空或超长是 `TaskKeyError`。HTTP 映射见主文档 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果)、[第 12.1 节](SPEC.md#121-跨能力调用一览) |
| TaskMode、TaskPriority、TaskOptionsError（声明与提交选项） | `TaskMode` 是声明的执行模式 `Normal`、`Map` 或 `MapReduce`；`TaskPriority` 是 `Low`、`Normal`（缺省）、`High` 三档，提交处 `.priority(..)` 或声明 `#[task(priority = ..)]` 设置；结果上限、重试次数与退避、attempt 期限这类选项取值越界时返回 `TaskOptionsError` | [SPEC 第 7.1 节](SPEC.md#71-封闭类型和声明)、[第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| TaskSubmitError | `ctx.submit(task).await` 的接纳错误：`Closed`、`NoExecutor`、`TooLarge`、`IdempotencyConflict`、`AdmissionTimeout`、`ResultsFull`、`TransactionUnsupported`、`InvalidTrigger`、`InvalidOptions` 与 `Storage` 等变体，存储确认丢失时是 `Storage` 里的 `CommitUnknown`（见 CommitUnknown 条目）。它实现 `CallFailure`，durable 订阅投递的 `EmitError::Submit` 沿用它的 code 与分类 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| TemplatesPlugin、render_template（服务端模板） | `templates` feature 的服务端 HTML 与邮件正文模板，对应 Laravel 的 Blade：`TemplatesPlugin` 启动时从 `templates.dir` 加载 MiniJinja 模板，handler 写 `ctx.render_template(name, data)` 得到可直接作响应的 `Rendered`，模板句柄 `Templates` 以 `Arc<Templates>` 放在 AppState；`.html`、`.htm` 与 `.xml` 自动 HTML 转义，模板缺失或渲染失败是 500 | [HTTP 扩展的服务端模板](guide/14-http-extras.md#服务端模板)，过滤器与热加载见 [templates README](../plugins/templates/README.md) |
| TenantId | `kxed::tenant::TenantId`：当前操作所属的可信租户，没有 `From<&str>`，请求参数不能直接变成它。有身份时来自 `CurrentTenant`；Cron、运维命令这类没有身份的代码写 `TenantId::trusted(value)`，空值或超长时返回 `IdentityError`：值来自调用方（命令参数、路径、请求体）时 `?` 转成 400 `invalid_identity`；值来自数据库、Cron 读出的租户或认证方的 subject 时是服务端的错，写 `.map_err(AppErr::invariant)?` 得到 `Settled` 的 500，见 [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应) | [AUTH 的租户](AUTH.md#租户) |
| TenantInsert | `#[tenant]` 实体 `Entity::insert(&ctx, model)?` 的返回类型：租户列已写成当前租户，只有 `exec`、`exec_without_returning`、`exec_with_returning` 与 `on_conflict_update`、`on_conflict_do_nothing` 两种冲突处理，不能再接 SeaORM 的 `on_conflict` | [SeaORM 的读写规则](../plugins/seaorm/README.md#读写规则) |
| TenantInsertMany | `#[tenant]` 实体 `Entity::insert_many(&ctx, models)?` 的返回类型，方法同 `TenantInsert`，对每一行生效 | [SeaORM 的读写规则](../plugins/seaorm/README.md#读写规则) |
| TenantUpdateMany | `#[tenant]` 实体 `Entity::update_many(&ctx, ..)?` 与 `tenant::update_many_in` 的返回类型：带租户条件、已核对过赋值的批量更新，只有 `exec` 与 `exec_with_returning` | [SeaORM 的读写规则](../plugins/seaorm/README.md#读写规则) |
| TestApp | `kxed::testing::TestApp`（`testing` feature）：在回环临时端口上启动整个 `App`，带 HTTP、WebSocket 与业务 TCP、UDP 客户端；`submissions::<T>()`、`emitted::<E>()`、`broadcasts::<E>(topic)` 与 `pushes::<E>(uid)` 取本进程准入的 Task、发布的 Event 与 broadcast、push 的 `E`，各带 `assert_*` 断言 | [上手教程的自动化测试](guide/02-http.md#自动化测试) |
| TestClock | `TestApp::clock()` 返回的测试时钟：`freeze()`、`travel(duration)`、`travel_to(time)`、`travel_back()`，对应 Laravel 的 `$this->freezeTime()` 与 `$this->travel(..)`。签名、认证记录与身份的过期以及进程内限流按它判断，handler 里用 `ctx.now()` 读同一时间；Task 存储的到期与 Cron 不受影响 | [testing README 的控制时间](../crates/kxed/src/testing/README.md#控制时间) |
| TestResponse、TestClient | `TestApp` 的 `get_json`、`post_json` 等方法 `.await` 后得到读完响应体的 `TestResponse`，用 `assert_status`、`assert_json`、`assert_error_code` 等可连写的断言；`TestClient` 是带身份的客户端，由 `client()`、`acting_as` 或 `session_client` 构造 | [testing README](../crates/kxed/src/testing/README.md#http-请求与断言) |
| TokenScope | 有状态 token 的授权范围：`Account`、`Abilities` 或 `Revoked`，受限 token 的权限是账户权限与 abilities 的交集 | [AUTH](AUTH.md#签发与使用) |
| topic | `Ws::join(topic)` 加入的命名连接组，成员只登记在连接所在进程；`broadcast(topic, event)` 投递到全部进程上加入了该 topic 的连接，尽力投递、不保证顺序。`ctx.topic_members(topic, limit).await` 返回集群级成员 `TopicMembers`（uid 去重、按字节序），越界或名额不足时返回 `TopicMembersError`；本进程的成员由宿主实现的 `TopicMemberSource` 提供 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast)，成员查询见 [kxed-presence 的 topic 成员查询](../capabilities/presence/README.md#topic-成员查询) |
| totp_setup、totp_setup_of、TotpAccounts（TOTP 管理） | `auth` feature 里用户自己管理 TOTP，对应 Laravel Fortify 的两步验证启用、停用与恢复码端点：`with_accounts()` 的账户表用 `ctx.accounts()?.totp_setup()`，自己的账户表实现 `TotpAccounts` 后用 `ctx.totp_setup(accounts)?`，路由挂在 `require_recent_auth` 之后；`TotpSetup::begin` 的结果 `TotpEnrollment` 整体作为 JSON 返回，`uri` 生成二维码，`secret` 供手动输入 | [auth README 的 JSON 应用的 TOTP 管理](../plugins/auth/README.md#json-应用的-totp-管理) |
| two_factor_login、two_factor_login_of、TwoFactorLogin、TotpSecret | `auth` feature 的 JSON 两步登录，对应 Laravel Fortify 的 two-factor challenge。`with_accounts()` 的账户表与 Fly 账户（`FlyTwoFactor`）写 `ctx.accounts()?.login(..)` 得到 `LoginStep`，启用了 TOTP 时是 `Challenge`，再用 `verify(challenge, code)` 完成；自管账户表实现 `TwoFactorAccounts`（`totp(subject)` 交回已存的 `StoredTotp`：解密后的密钥与最近一次成功的 step），用 `ctx.two_factor_login()?` 的 `TwoFactorLogin`，`TotpSecret` 是应用交回的密钥，已过密码、待做两步验证的登录是 `PendingLogin`；密钥不是合法 base32 或取不到随机数时返回 `TotpError` | [auth README 的 JSON 两步登录](../plugins/auth/README.md#json-两步登录) |
| Uid | `kxed::net::Uid(Bytes)`：业务自定的用户标识，`Ws::bind` 绑定、`push` 寻址，`&str` 与 `String` 可直接传入；同一 uid 可以同时绑定多条连接。登录用户的 uid 是 `Identity::uid()`，即 `<guard>:<subject>`，自定 uid 不写成这种形状，否则 `push` 返回 `PushError::InvalidGuard` | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| Unconfirmed（push） | `push` 的结局之一：推送已交出但没有拿到投递确认，可能已送达也可能没有，错误码 `push_unconfirmed`，HTTP 504 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| unique（唯一键）、UniquePolicy、Unique | `#[task(unique = "order:{order_id}")]` 或提交处 `.unique(key)`：同键的那一条结束前再提交拿回它、不重复入队，对应 Laravel 的 `ShouldBeUnique`；`UniquePolicy` 选挡到结束（`UntilFinished`）还是挡到开始执行（`UntilStarted`），需要持久 Task 存储 | [后台任务的去重与并发限制](guide/04-tasks.md#去重与并发限制)，合同见 [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| Valid、ValidationRejection、FieldViolation | `validate` feature 的请求校验：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>` 在 handler 之前校验，不合格返回 422，响应的 `violations[]` 每项是一个 `FieldViolation`；`ValidationRejection` 是它的 rejection 类型，handler 自己判定的字段错误用 `new_localized(..)` 构造。Fly service 的同类入口见「ResourceError、RecordError」 | [HTTP 教程的验证](guide/02-http.md#验证)、[返回错误](guide/02-http.md#返回错误) |
| VerifiedWebhook、WebhookSource、WebhookScheme | 入站 webhook 验签：为每个来源写一个实现 `WebhookSource` 的类型，`NAME` 选配置 `webhooks.<name>`，handler 参数写 `VerifiedWebhook<来源>`，按原始 body 校验签名与时间戳，失败 403 `signature_invalid`。`SCHEME` 取 `WebhookScheme`，与 Identity 的 scheme 同词不同义，见[多义词](#scheme) | [签名与 webhook 教程的接收 webhook](guide/18-signing-webhooks.md#接收-webhook)，格式见 [SPEC 的加密与签名](SPEC.md#加密与签名) |
| Ws、WsFrame、CloseReason | `App::ws(path, handler)` 的 handler 收一条连接 `Ws`：`recv().await` 读出下一帧 `WsFrame`（`Text` 或 `Binary`），对端离开时为 `None`，`send_text` 写回。`ctx.disconnect_user(uid, CloseReason)` 断开一个用户的全部连接：`Unauthorized` 发 close code 4001，`PolicyViolation` 发 1008，客户端遇到这两个 code 不自动重连 | [WebSocket 的 Ws 的方法](guide/03-websocket.md#ws-的方法)、[断开用户](guide/03-websocket.md#断开用户) |
| WsRoutes、ConnectionSink | 第三方 plugin 只依赖 `kxed-core` 注册 WebSocket 时用的合同：`WsRoutes` 是 framework state 里的路由表，只能在 `build` 或 `start` 里注册，host 在第一个 `ready` 之前 seal；`ConnectionSink` 是连接对 handler 暴露的写入面，由 host runtime 实现 | [PLUGIN 第 6 节](PLUGIN.md#6-注册-websocket-handler) |
| 持久模式 | Task 安装了共享 TaskStore 的模式：任务、计划、图与结果存在存储里，进程失效后由其他进程按租约接管 | [Task 存储协议](../capabilities/task/STORAGE.md) |
| 持久订阅 | `#[on(E, durable)]` 的订阅者：`ctx.emit(event)` 为每个持久订阅者提交一个持久 Task，至少执行一次。订阅者首参写 `&TaskCtx` 时用 `ctx.delivery_key()` 对副作用去重，发布方写 `.key(k)` 让重发不重复投递 | [SPEC 第 7.9 节](SPEC.md#79-event) |
| 投递键（delivery key） | `TaskCtx::delivery_key()`：同一条 Task 记录每次 attempt 都相同的 `IdempotencyKey`，提交时带了幂等键就取它，否则由 TaskId 派生；handler 用它对外部副作用去重 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| 第三方再导出 | 原样再导出、不另作定义的上游类型：prelude 的 `StatusCode`（http）与 `Bytes`（bytes），http-client 的 `Method`（reqwest），seaorm 的 `DatabaseConnection`（sea-orm），session 的 `SessionStore` 与 `Expiry`（tower-sessions），object-store 的 `ObjectPath`（object_store 的 `Path`），redis 的 `RedisPool`（fred 的 `Pool`），SDUI 的 `Value`（serde_json）。用法以上游文档为准 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| 对象存储本机目录 | `object-store` feature 的本机目录后端，对应 Laravel 的 `local` disk：配置 `object_store.local.root` 后对象存进这个目录，handler 照样经 `ctx.object_store()?` 读写。它是进程内数据面，多进程只有目录是全部进程共享的挂载时才能用，并要列进 `fabric.allow_process_local` | [object-store README 的本机目录与内存存储](../plugins/object-store/README.md#本机目录与内存存储)，扩容见 [SCALING](SCALING.md#扩容前后对照) |
| 队列分组（queue） | `#[task(queue = "..")]` 把一类 Normal Task 的本进程并发限制在该队列的并发之内，名额用尽时其他队列照常执行；声明即存在，不需要配置。`tasks.queues.<name>` 的一组设置是 `QueueSettings`（`concurrency` 与 `consume`），`TaskService::queue_states` 给出每个队列的 `QueueState`（共享控制行的暂停与并发覆盖、本进程的 `consume` 与 `running`），运行期暂停与改并发失败是 `QueueControlError` | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 具名监听 | `App::tcp(name, TcpService)` 与 `App::udp(name, UdpService)` 注册的业务 TCP、UDP listener，地址取 `server.tcp.listeners.<name>.bind` 与 `server.udp.listeners.<name>.bind`。`TcpService` 带连接 handler、分帧 codec、帧长上限与可选地址，handler 收到的一条连接是 `Tcp`，UDP 一个数据报的收发面是 `Udp`，都在 `kxed::net` | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| 角色与权限 | `Grants` 的两类名字：角色精确匹配；权限 `*` 覆盖全部，以 `.*` 结尾的覆盖该前缀下的权限。handler 用 `require_role`、`require_permission` 判定，缺少时 403 `forbidden`；按 URL 路径与 HTTP method 的策略由 `AuthorizationPlugin` 裁决 | [AUTH 角色与权限](AUTH.md#角色与权限) |
| <a id="db-identity"></a>库身份 | 事务内写入前判定调用方事务与目标表是否在同一个库的依据，Task 的 `.within`、auth 与 Fly 的 `*_within` 方法共用同一比法，各后端的比对项见链接的 Task 存储文档 | [Task 存储的事务内接纳](../capabilities/task/STORAGE.md#事务内接纳)，取不到身份时的结局见 [排查表](guide/troubleshooting.md) |
| 两步验证（two_factor） | 密码之后再交一个 TOTP 码或恢复码的登录，界面与中文文档只用这个叫法，代码与错误码写 `two_factor`；专指算法时写 TOTP，「验证器」只指生成 TOTP 码的 App。JSON 应用的写法见 two_factor_login 条目，Fly 后台的账户页自带同一流程 | [NAMING 第 2 节](NAMING.md#2-公开类型与-trait)，Fly 的流程见 [账户与会话](FLY.md#账户与会话) |
| 事务内提交 | `ctx.submit(task).within(&txn)` 与 `ctx.emit(event).within(&txn)` 在调用方的 sea-orm 事务里接纳，事务回滚则 Task 不存在、Event 的订阅者都不执行；只支持 SQL 存储，库的判定见 [库身份](#db-identity) | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| 死信（Dead） | `#[task(dead_letter)]` 与 durable 订阅投递的失败终态：重试用尽、业务错误、panic、超时、编解码失败或接管用尽丢失时进入，按 `tasks.dead_letter_retention` 保留。`TaskService::dead_letters` 按 `DeadLetterQuery`（`name`、`after`、`limit`）列出一页 `DeadLetterPage`，每条带最后一次失败 `DeadLetterFailure`，翻页与按页重放用不透明游标 `DeadLetterCursor`（文本解析失败是 `ParseDeadLetterCursorError`）；`requeue_dead` 与 `requeue_dead_letters` 重新入队 | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 显式内存模式 | Task 没有安装 TaskStore 的模式：状态只在进程内存里，Cron 按 Fabric HRW 选 owner，进程消失即丢失 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| 沿用业务库 | 没写 `tasks.storage.url` 时 Task 存储用 `database.url` 指向的 SQL 业务库，`.within(&txn)` 因此能加入业务事务。条件是开了 `seaorm-*` feature、`database.url` 是非内存的 SQL 库、应用有 Task 声明或 durable 订阅者，不满足时 `.within` 返回 500 | [CONFIGURATION 的 `tasks.storage.url` 行](CONFIGURATION.md#配置键) |
| 载荷编码 | Task 输入与结果、Event、Resident 消息与 reply、dispatch 参数与返回值用 CBOR 编码，保留字段名；加字段写 `#[serde(default)]` 即可与旧进程互通，改类型在解码时明确失败 | [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容) |

#### 失败分类

失败判定只有 `CallFailure::class()` 一个入口，一个错误只回答一次「能不能重试」。框架错误与 plugin 错误转成 `AppErr` 时记下来源的分类，`?` 之后结论不变。包着业务错误的框架类型（`TaskFailure`、`TaskOutputError`、`ResidentCallError` 的 `Business` 与 `Activate`、dispatch 的 `E`）一律取业务错误自己的分类，从哪个入口读都是同一个结论。

| 方法 | 回答什么 | 判定 |
| --- | --- | --- |
| `class()` | 能否原样重发、返回哪个 HTTP 状态码 | 取 `FailureClass`：`NotExecuted` 确定没执行，一律 503；`Indeterminate` 结果未知，是 502、504 或 500（没有记录分类的 500，例如 `AppErr::internal` 与 io 错误，属于它）；`Settled` 结局已定，用错误自己的状态码。没有记录分类时按状态码推出：503 是 `NotExecuted`，其余 5xx 是 `Indeterminate`，4xx 是 `Settled`。接线错误与开发期用法错误（缺 plugin、缺登记、缺 layer、缺 `app.key`，模板或路由声明写错，`update_checked` 缺版本值，码的清单见 [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应)）由 `AppErr::wiring` 构造，是未执行的 `Settled` 500；服务端数据违反不变量用 `AppErr::invariant`，是 `may_have_executed()` 为真的 `Settled` 500 |
| `may_have_executed()` | 副作用是否可能已经提交，重发前要不要先核对结果 | 缺省等于 `class() == Indeterminate`，只对 `Settled` 有覆写意义：`#[derive(CallFailure)]` 的 `Settled` 变体缺省为真，写 `executed = false` 才为假。不影响重试判定 |
| `code()` | 客户端按什么分支 | 机器码，进响应 JSON 的 `error` 字段，与分类无关 |
| `after_side_effect()` | 副作用已提交之后再失败，怎样不让客户端重发 | `NotExecuted` 改成 500 `Indeterminate` 并去掉 `Retry-After`，其他分类不变；`Result` 上写 `.after_side_effect()?`（方法来自 prelude 匿名引入的 trait `AfterSideEffect`），它返回的错误类型是 prelude 里的 `SideEffectFailure`（改写过的 `AppErr`，`?` 直接转回 `AppErr`）；业务错误类型是 `#[derive(CallFailure)]` 枚举时给一个 `indeterminate` 变体标 `after_side_effect`，写法相同，见 [SPEC 第 5.1 节](SPEC.md#51-http) |
| 重试 | 框架或调用方要不要再执行一次 | 全部消费方用同一个判定 `class().can_retry(idempotent)`：`NotExecuted` 总是重试，`Indeterminate` 只在 `idempotent` 为真时重试，`Settled` 不重试。`idempotent` 的取值：`CallRetry` 缺省为假，链式写了 `.idempotent()`（`CallRetry::new(n).idempotent()`）为真；Task 的 `RetryPolicy::fixed` 与 `exponential` 为假，加 `.idempotent()` 或声明 `#[task(retry = "at_least_once")]` 为真；durable 订阅固定为真。Task 的输入解码失败（handler 没运行）归 `NotExecuted`，结果编解码失败归 `Settled`；错误类型没有实现 `CallFailure` 时按 `Indeterminate` 处理；声明 `retry = "at_least_once"` 的 Task 与 durable 订阅要求它实现，否则编译失败 |

怎么写重试见 [上手教程的重试与错误分类](guide/04-tasks.md#重试与错误分类)，HTTP 与 gRPC 映射见 [SPEC 第 12.1 节](SPEC.md#121-跨能力调用一览)。

### Livecell、SDUI 与 Fly

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| AccountAdmin、AccountAdminRef、FlyAdmin（管理面） | 登录页之外的账户写入：`AccountAdmin` 是自写 `AccountService` 的实现方实现的 trait，`AccountAdminRef` 是框架经它调用实现的装箱句柄，`FlyAdmin` 是命令、Seeder 与 handler 用的一层，失败已是带状态码的 `AppErr`。命令、Seeder 与没有登录者的 handler（自助注册）用 `FlyAccounts::admin()`；handler 代登录者写入用 `admin_for(actor)`，`actor` 由 `actor_of(&viewer).await` 从可信 viewer 取得，审计日志记下 `actor`，成员写入按内置页面的上限判定，其余写入要调用者是运维，越权 403 `fly_account_denied`；查询方法 `find_user_id`、`find_role` 与 `AccountAdmin` 同名 | [FLY 的账户运维命令](FLY.md#账户运维命令) |
| AccountForm、AccountPage、SimplePage（认证表单） | SDUI 的原生 HTTP 认证页：`AccountPage` 按 builder 顺序组合内容与 `AccountForm`，表单用原生 POST 提交，密码不写进 Livecell 可恢复的字段快照，每个输入是 `AccountInput`，`document(csrf)` 把宿主给的 token 写进每个 POST 表单；`SimplePage` 是登录这类不在面板骨架里的页面用的窄页面壳 | [SDUI 的认证表单](SDUI.md#认证表单) |
| ActionGroup、ActionBar 与动作预设 | SDUI 的按钮与动作：`Button` 与 `Link` 是触发元素，`ActionGroup` 把一组动作收进以分组按钮触发的 Menu 或并排渲染（`ActionGroupAlignment` 选面板对齐），`ActionChrome` 是全部动作共用的外观；预设 `CreateAction`、`EditAction`、`ViewAction`、`ReplicateAction` 与 `DeleteAction` 给出常用动作的配色与确认框。`ActionBar` 是表格选中行后出现的批量操作条（`ActionBarPosition` 选位置，文案是 `ActionBarTexts`） | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值)、[批量操作条](SDUI.md#批量操作条) |
| Affix、Popover、Tooltip、Menu、Anchor（浮层与锚点） | SDUI 的浮层组件：`Tooltip`、`Popover`、`HoverCard`、`Popconfirm`（方向是 `OverlayPlacement`），Drawer 的滑出方向 `DrawerPlacement` 与浏览器回传的开合 `DrawerToggle`，钉住元素的 `Affix`（`AffixPosition`），下拉菜单 `Menu` 与 `MenuItem`（`MenuPlacement`），页内锚点导航 `Anchor` 与 `AnchorLink`（`AnchorDirection`、`AnchorVariant`） | [SDUI 的浮层](SDUI.md#浮层)、[Menu](SDUI.md#menu)、[Anchor](SDUI.md#anchor) |
| Alert、Progress、Skeleton、Spin（反馈组件） | SDUI 的反馈组件：提示条 `Alert`（`AlertKind`）、空态 `EmptyState`、加载 `Spin` 与覆盖父容器的 `LoadingOverlay`、骨架屏 `Skeleton` 与 `SkeletonBlock`、进度条 `Progress`（`ProgressKind`、`ProgressStatus`）、环形进度 `RingProgress` 与 `RingSection`、半圆进度 `SemiCircleProgress`（`SemiCircleLabelPosition`、`SemiCircleOrientation`），结果页的状态是 `ResultStatus` | [SDUI 的反馈](SDUI.md#反馈)，半圆进度见 [饼图、仪表盘与半圆进度](SDUI.md#饼图仪表盘与半圆进度) |
| Alpine CSP 子集 | Alpine CSP 构建能解析的表达式范围：单个表达式、字面量、成员访问、调用、运算与赋值，不含多语句、箭头函数、模板字符串与全局对象。服务端模板与 `.alpine()` builder 只能写这个子集 | [LIVECELL](LIVECELL.md#alpine-csp-子集) |
| Assets、Script、Style（页面资产） | kxed-livecell 的浏览器资产：`Assets` 是页面要加载的脚本与样式表，每项是 `Script`（加载顺序 `ScriptOrder`）或 `Style`，来源 `AssetSource` 只有同源文件与远程 URL 两种，`AssetDescriptor`（来源 `AssetDescriptorSource`）是随 wire 消息发给浏览器、带 key 的资产描述，`CompiledAsset` 与 `CompiledRemote` 是 `style!`、`script!` 登记、编进 binary 的条目，不在 rustdoc 里列出。`livecell.assets.local_dir` 覆盖的结果是 `AssetOverrideReport`，导出到 CDN 目录的结果是 `AssetPublishReport`，目录不可用时显式失败为 `AssetDirError` | [LIVECELL 的资产交付](LIVECELL.md#资产交付) |
| Badge、Tag、Avatar、Timeline（展示组件） | SDUI 的数据展示组件：`Badge`（`BadgeVariant`）、`Tag`、`Code`、`Indicator`（`IndicatorPosition`）、`Divider`（`DividerLabelPosition`、`DividerOrientation`）、头像 `Avatar` 与 `AvatarGroup`、图片 `Image`（`ImageFit`）、搜索词高亮 `Highlight`、按键 `Kbd`、折叠长文 `Spoiler`、`Card` 与 `CardSection`、时间轴 `Timeline` 与 `TimelineItem`（`TimelineMode`、`TimelineSide`）、JSON 查看器 `JsonView`，数字格式化是 `NumberFormatter` | [SDUI 的数据展示组件](SDUI.md#数据展示组件)、[Card](SDUI.md#card)、[Avatar 与 Image](SDUI.md#avatar-与-image) |
| Builder、Repeater、KeyValue、FileUpload（组合字段） | SDUI 里装一组值的字段：`Builder` 由多种 `BuilderBlock`（类型 `BuilderType`）组成，`Repeater` 逐项重复同一份 schema（每项 `RepeaterItem`，表格模式的一列是 `RepeaterColumn`），`KeyValue` 编辑键值对（每行 `KeyValueEntry`），`FileUpload` 上传文件（面板排布 `FilePanelLayout`） | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值)、[校验与提交面](SDUI.md#校验与提交面) |
| Builtin、BuiltinMessage | 编译进代码的一份 FTL 目录与指向其中一条文案的引用：SDUI 与 Fly 各带一份内置目录，应用把自己的文案编译进 `static MESSAGES: LazyLock<Builtin>` 并经 `LivecellPlugin::with_messages` 交给 runtime；取法与查找顺序以主文档为准 | [SDUI 界面语言](SDUI.md#界面语言)、[LIVECELL 的内置提示的文案](LIVECELL.md#内置提示的文案) |
| ChartWidget、Stat、GaugeChart、Widgets（仪表盘卡片） | SDUI 的仪表盘部件，都不取数、只渲染调用方给的值：`Widgets` 排一组实现 `Widget` 的卡片，外壳是 `WidgetChrome`，数据状态是 `WidgetStatus`；`ChartWidget` 画柱、线、面积、环与饼图（`ChartKind`，序列 `ChartSeries`，扇区标签 `SliceLabels`），`GaugeChart` 是仪表盘（`GaugeIndicator`、`GaugeSweep`），`Stat` 与 `StatWidget` 是统计数字（取值 `StatNumber`，趋势 `StatTrend`）；`Bounds` 与 `Plot` 是绘图用的取值范围与绘图矩形 | [SDUI 的只读详情与仪表盘](SDUI.md#只读详情与仪表盘)、[饼图、仪表盘与半圆进度](SDUI.md#饼图仪表盘与半圆进度) |
| Closure、IntoClosure、ClosureCtx | SDUI 组件取值方法的参数：`Closure<T>` 包着一个 `Fn(&ClosureCtx<'_>) -> T`，静态量也包成同一种值，render 时才求值；方法收 `impl IntoClosure<T>`，`T` 本身与闭包都能直接传。`ClosureCtx` 是求值时的上下文。与 Fly 导航的 `Label` 的区别见 Label 条目 | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值) |
| CodeEditor、MarkdownEditor、RichText（编辑器字段） | SDUI 的编辑器字段：`CodeEditor` 是带 Prism 语法高亮的代码输入框（语言 `CodeSyntax`），`MarkdownEditor` 带工具栏按钮 `MarkdownButton` 与预览，`RichText` 是基于 Trix 的富文本，提交面先按白名单清洗，工具栏按钮与分组是 `RichTextTool` 与 `RichTextToolGroup` | [SDUI 的编辑器字段](SDUI.md#编辑器字段) |
| Column、TableColumn（表格列） | SDUI 表格的一列：`TableColumn` 是列的合同，`Column` 是全部列共用的状态（对齐 `ColumnAlign`、固定 `ColumnFixed`），一次单元格渲染的已解析态是 `PreparedColumn`。内置列有 `TextColumn`、`NumberColumn`、`DateColumn`、`BadgeColumn`、`IconColumn`、`ImageColumn`、`ColorColumn`、`ProgressColumn`、`RatingColumn`、`JsonColumn`，可编辑列 `TextInputColumn`、`SelectColumn`（选项 `ColumnOption`）、`CheckboxColumn`、`ToggleColumn` 共用控件状态 `ColumnEdit` | [SDUI 的表格](SDUI.md#表格)，自定义列见 [LIVECELL-COMPONENT 第 6 节](LIVECELL-COMPONENT.md#6-自定义-column) |
| Panel::dashboard、DashboardContract、DashboardWidget | Fly 仪表盘页的契约：`DashboardContract` 给页面名字、导航图标与卡片清单，经 `Panel::dashboard` 注册成 Panel 导航里的一页；每块卡片实现 `DashboardWidget`，`load` 按可信 viewer 取数、结果是 `WidgetData`（`empty()` 显示「暂无数据」，与真实的 0 区分），`build` 同步组装 SDUI widget；注册出的页面组件是 `DashboardPage`，取数只在 mount、刷新与重试事件里发生。SDUI 的 `Dashboard` 是不取数的页面骨架，两者不是同一个类型 | [FLY 的仪表盘](FLY.md#仪表盘) |
| DataScope | Fly SeaORM 数据服务的租户与归属条件：`scope_resolver(Viewer)` 每次操作返回一份，`DataScope::tenant(column, value)` 把条件加进查询、总数、更新与删除并固定新建记录的归属值，共享数据显式写 `DataScope::global()`。与 kxed 后端的 `#[tenant]` 是两套写法，见[多义词](#tenant) | [FLY 的可选 SeaORM 数据服务](FLY.md#可选-seaorm-数据服务) |
| DatePicker、RangePicker、TimePicker（日期字段） | SDUI 的日期字段：`DatePicker`、`DateTimePicker` 与 `TimePicker` 默认是原生控件，`calendar()` 或非日粒度的 `CalendarLevel`（`Month`、`Year`）改用服务端月历；`RangePicker` 是日期区间，解析后的取值是两端都可能缺席的 `DateRange` | [SDUI 的日期字段](SDUI.md#日期字段) |
| Document、HeadTag、Slot、PageChrome（页面文档） | 首屏 HTML 文档的结构：`Layout::document` 产出 `Document`，`head` 是一组 `HeadTag`（meta、link、style、script），`body` 是一组具名 `Slot`，结构不合法（缺 `<main>` 或其属性、标签或属性非法、slot 重名）时返回 `DocumentError`；`PageChrome` 是 mount 结束后抓取的 `<title>` 与页头主副标题，随 `MountedPage` 交给 `Layout` | [SDUI 的页面文案与 Document](SDUI.md#页面文案与-document)、[LIVECELL 第 6 节](LIVECELL.md#6-render-和-morph) |
| Fieldset、Grid、Tabs、Wizard（布局） | SDUI 的布局容器：`Fieldset`、`Section`、`Group`、`FusedGroup`（控件拼成一体）、`Grid`（列数 `GridColumns`，字段占的列数 `ColumnSpan`）、页签 `Tabs` 与 `Tab`（`TabPlacement`、`TabsType`）、折叠 `Collapse` 与 `CollapsePanel`（开合变化 `CollapseChange`）、分步向导 `Wizard` 与 `Step`（`StepStatus`、`StepsVariant`） | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值)、[折叠、页签与步骤](SDUI.md#折叠页签与步骤)，自定义布局见 [LIVECELL-COMPONENT 第 4 节](LIVECELL-COMPONENT.md#4-自定义-layout) |
| find_member_tenant、find_tenant（成员租户与租户） | 两个名字两种安全语义：`AccountService::find_member_tenant(viewer, tenant)` 核对成员资格，viewer 不是成员时为 `None`；`AccountAdmin::find_tenant(id)`、`FlyAdmin::find_tenant(id)` 与 `SeaOrmAccountService::find_tenant(id)` 是管理面的按 id 读取，只看租户是否存在，不能代替成员核对 | [FLY 的账户与会话](FLY.md#账户与会话) |
| FlyAccountPlugin、FlyAccounts、AccountService（Fly 账户） | Fly 账户的三层：`FlyAccountPlugin` 是注册登录、账户、租户与 TOTP 路由的 plugin，复用 `AuthPlugin` 的可撤销会话与 `SessionPlugin` 的 cookie；`FlyAccounts` 是 `ctx.fly_accounts()?` 取得的句柄，实现账户 validator 与 `PanelAccess`，登记租户角色与运维范围，给出管理面；`AccountService` 是应用可替换的持久化合同，拥有密码哈希、限流、成员资格、凭据版本与一次性代码，参考实现是 `SeaOrmAccountService`。`FlyAccountPlugin::seaorm` 与 `::database` 返回组合 plugin `FlyDatabaseAccountPlugin`，它是账户路由加内嵌的 `SessionPlugin` 与 `AuthPlugin`，依赖 `SeaOrmPlugin`，内嵌 `AuthPlugin` 的 builder 只在这个类型上；它的 `with_panels` 回调拿到 `FlyPanels`（账户句柄与连接），在里面建 Panel 与 Resource | [FLY 的账户与会话](FLY.md#账户与会话) |
| FlyTwoFactor、fly_two_factor | Fly 账户给 SPA 或移动端开 JSON 登录的句柄：handler 写 `ctx.fly_two_factor()?` 取，`login`、`verify` 与 `auth_sessions()` 与 auth 的 `ctx.accounts()?` 同名同形，按账户所属 guard 签 challenge 与签发。两步流程见 two_factor_login 条目 | [FLY 的账户与会话](FLY.md#账户与会话) |
| FormState、ResourcePage（SDUI 表单页骨架） | `FormState` 是表单页的服务端状态：装载时的取值 `initial` 是组件 state，客户端写入只在 field store 里，提交面取两者的合并视图；`ResourcePage` 是页面 chrome，`heading` 是页面主标题，`title` 是文档标题 | [SDUI 的校验与提交面](SDUI.md#校验与提交面)、[布局与导航](SDUI.md#布局与导航) |
| GlobalSearch、GlobalSearchSource（全局搜索） | SDUI 的全局搜索框：状态在 `GlobalSearchState`，浏览器事件的含义是 `SearchEvent`，取数状态是 `SearchStatus`；取数时把 `SearchQuery`（搜索词、`limit` 与 viewer）交给 `GlobalSearchSource::search`，已有异步函数时用 `search_loader(闭包)` 得到 `SearchLoader`，每条结果是 `SearchResult`（`group` 决定落在结果面板哪一段），失败返回 `GlobalSearchError`、面板保留上一批结果 | [SDUI 的布局与导航](SDUI.md#布局与导航) |
| GuardBinding、set_guard、clear_guard（账户 service 的 guard 绑定） | 账户 service 记下账户所属认证 guard 的合同：`FlyAccounts` 在 start 时调用 `AccountService::set_guard(guard)` 绑定，按 viewer 读写账户的方法只认这个 guard 的 viewer；start 成功后的 shutdown 调用 `clear_guard(guard)` 撤回这次绑定。自写 service 放一个 `kxed_livecell_fly::account::GuardBinding` 字段保存绑定，同名绑定按次数计，绑定几次就撤回几次；全部撤回后 `accepts` 返回 `false`，`account_id_of(&viewer)` 把 guard 核对与 subject 解析合成一步。与成员守卫 `ManagerGuard` 无关，见[多义词](#guard) | [FLY 的账户与会话](FLY.md#账户与会话) |
| Html | kxed-livecell 的类型化 HTML 值，带内容与它用到的 `Assets`：runtime 层组件直接返回它，产品组件组合 `HtmlXXXX` 元素 builder，不拼字符串；用户文本走 `Html::text` 转义，原样输出只用于框架生成或常量标记 | [LIVECELL-COMPONENT](LIVECELL-COMPONENT.md)、[SDUI 的 Schema 与求值](SDUI.md#schema-与求值) |
| Infolist、TextEntry（只读详情） | SDUI 一条记录的只读详情：`Infolist` 按记录渲染一组 entry，entry 的合同是 `InfolistEntry`，共用外壳是 `Entry`（对齐 `EntryAlign`、字重 `EntryWeight`、缺省值 `EntryDefault`），一次渲染的已解析态是 `PreparedEntry`。内置 entry 有 `TextEntry`、`NumberEntry`、`BooleanEntry`、`CodeEntry`、`ColorEntry`、`IconEntry`、`ImageEntry`、`UrlEntry`、`ListEntry`、`KeyValuesEntry`、`RepeatableEntry`、`JsonEntry`，`Split` 把几列排在一行，label 与值的相对位置是 `DescriptionsLayout` | [SDUI 的只读详情与仪表盘](SDUI.md#只读详情与仪表盘)，自定义 entry 见 [LIVECELL-COMPONENT 第 5 节](LIVECELL-COMPONENT.md#5-自定义-entry) |
| Label、IntoLabel（Panel 导航条目） | `Label` 是 Panel 侧栏导航条目的名字加可选图标：名字在每次 mount 时按 page 语言求值，图标在 render 时求值。`Panel::page(path, label, factory)` 的名字参数收 `impl IntoLabel`：固定文案或 `Label`；按语言变化的名字写 `Label::new(\|page\| ..)`，其闭包收 `&Language`、每次 mount 求值，`IntoClosure` 的闭包收 `&ClosureCtx`、每次 render 求值，见 Closure 条目 | [FLY 的 Panel](FLY.md#panel) |
| List、ListState、ListPaging（列表组件） | SDUI 的列表组件：`List` 渲染 `ListState` 已经取回的记录，render 不取数；翻页形态 `ListPaging` 是页码链接（`Pages`）或「加载更多」（`LoadMore`），文案整组在 `ListTexts` | [SDUI 的表格](SDUI.md#表格) |
| ListPage、CreatePage、EditPage、ViewPage（Resource 页面） | Fly 按 `ResourceContract` 生成的四个页面组件：列表、新建、编辑与详情。列表页整行点击去哪里由 `RecordTarget`（`Edit`、`View`、`None`）决定，新建保存后去哪里由 `AfterCreate`（`Index` 或 `Edit`）决定 | [FLY 的 Resource 与页面](FLY.md#resource-与页面) |
| Livecell、runtime_error_of | `ctx.livecell()?` 返回的句柄 `Livecell`，提供 `notify`、`broadcast`、`broadcast_all`、`publish` 与 `language`，错误已是 `AppErr`，寻址与 `ctx.push`、`ctx.broadcast` 一致。直接调 runtime 方法返回 `RuntimeError`，`runtime_error_of` 把它转成 `AppErr` | [LIVECELL 的事件之外通知用户](LIVECELL.md#事件之外通知用户) |
| LivecellAppCtx、AppCtxLivecell | 方向相反、名字只差语序的两个类型。`AppCtxLivecell` 是 ctx 扩展 trait，`ctx.livecell()?` 取上一条的 `Livecell` 句柄；`LivecellAppCtx` 是页面一侧取 `AppCtx` 的槽位，页面组件与 Resource service 在 `App::run` 之前持有它，start 之后经 `call(\|app\| ..)` 调用 Task、Event 与 Resident，失败是只用来 `?` 的 `PageCallError`，转成 `LiveError` 或 Fly 的 `ResourceError` 时按各自的映射归类 | [LIVECELL 的页面动作调用 kxed 能力](LIVECELL.md#页面动作调用-kxed-能力)、[事件之外通知用户](LIVECELL.md#事件之外通知用户) |
| LivecellLimits | Livecell runtime 的全部显式上限：全局与每 session 的 page 数、每 page topic、请求与响应字节、命令与 mount 期限、上传字节与票据、通知条数、`resume_idle_timeout` 与 `unconnected_idle_timeout` 等，`LivecellRuntime::with_limits` 与 `LivecellPlugin::with_limits` 设置，不合法时构造失败 | [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期) |
| LiveError | Livecell 组件错误类型，kind 为 `Invalid`、`Forbidden`、`NotFound`、`Conflict`、`Unconfirmed`、`Unavailable`、`Internal`，决定 wire code、HTTP 状态码与日志级别，类别是 `LiveErrorKind`；`LiveResult<T>` 是 `Result<T, LiveError>`，`LiveResultExt` 把任意底层错误归为依赖故障或内部错误，原文只进 source | [LIVECELL 第 5 节](LIVECELL.md#组件错误) |
| LiveNotice、NotificationRecord、NotificationRenderer（会话通知） | Livecell 事件之外按收件人投递的通知：`LiveNotice` 是一条通知（纯文案或 SDUI 的富通知），投递到 session 后是 `NotificationRecord`，`NotificationRenderer` 把它渲染成页面右上角的通知列表 | [LIVECELL 的事件之外通知用户](LIVECELL.md#事件之外通知用户) |
| LiveTest | Livecell 的组件测试驱动：`runtime.test(path, viewer).await` mount 一张页面，经浏览器同一条 `$batch` 命令路径 `set` 字段、`call` 动作，再用 `assert_see`、`assert_redirect`、`assert_has_errors`、`assert_dispatched` 断言，对应 Livewire 的 `Livewire::test(..)`；只比较文本与 Effect，不做 DOM 选择器 | [LIVECELL 的组件测试驱动](LIVECELL.md#组件测试驱动) |
| ManagerGuard、manager_guard（保住管理员） | 改成员角色与移出成员时在写入事务里判定的守卫：`ManagerGuard::keep(&managers)` 不让租户失去最后一个管理员，`ALLOW_NONE` 有意允许清空，`with_actor` 与 `with_operators_in` 再接上调用者的授予上限与运维范围。`FlyAccounts::manager_guard()` 是 `with_roles` 登记的那一份，`FlyAdmin::with_manager_guard` 换一份；自己实现 `AccountAdmin` 时在事务里锁住行，把读到的目标角色、是否另有管理员与调用者角色填进 `ManagerFacts` 交给 `check`；与认证 guard 无关，见[多义词](#guard) | 写法与判定表见 [FLY 的参考实现](FLY.md#参考实现-seaormaccountservice) |
| MembersResource、UsersResource | Fly 内置的本租户成员页与全站用户管理页（`{panel}/members` 与 `{panel}/users`），对应 Filament 的用户 Resource：用 `FlyAccounts::members_resource::<Roles>()?` 与 `users_resource::<Roles>()?` 取得并交给 `Panel::resource`。成员页要账户 plugin 登记 `with_roles::<Roles>()`，用户管理页另要 `with_operators(..)`；成员页里不在 `Roles` 里的角色（运维租户里的运维角色）不归租户管理员管。成员页给租户管理员管本租户，用户管理页只给 operator（运维）。这两个方法的失败是 `FlyAccountResourceError`（账户还没接好、没有 `with_roles` 登记、`R` 与登记的角色不同，用户管理页另有 `Operators` 不可用），都在 `with_panels` 回调里让启动失败 | [FLY 的内置成员页与用户管理页](FLY.md#内置成员页与用户管理页) |
| morph | Livecell 浏览器端按服务端返回的 HTML 就地更新 DOM 的方式 | [LIVECELL](LIVECELL.md) |
| MountCtx、RenderCtx、QueryCtx、EventCtx（组件生命周期上下文） | Livecell 组件各阶段的上下文：`mount` 收 `MountCtx` 做异步取数，`render` 收只读 `RenderCtx` 同步渲染（`RenderOperation` 区分 runtime 驱动的渲染与直接渲染），只读 `query` 收 `QueryCtx`，事件收 `EventCtx`；四者都实现 `PageLanguage`，SDUI 的 `ClosureCtx` 同样实现 | [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期) |
| MountReason | `mount` 的进入原因：`Initial` 是业务首次进入，只在这里做一次性副作用；`Navigate` 是站内导航到本页；`Remount` 是换进程后按 store 快照重挂。后两种不重做一次性副作用 | [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期) |
| Navigation、NavigationItem、PanelLayout（面板与导航） | SDUI 的面板骨架与导航声明：`PanelLayout` 渲染 sidebar、topbar 与 content 三段，内容宽度档位是 `ContentWidth`，品牌区是 `Brand`，配色切换是 `ThemeSwitch`；`Navigation` 声明分组 `NavigationGroup`、条目 `NavigationItem`、徽标 `NavigationBadge` 与激活判定 `NavigationActive`，`resolve` 经 `NavigationAccess`（闭包写法 `NavigationAccessFn`，全放行是 `AllowAllNavigation`）裁决后得到 `ResolvedNavigation`（`ResolvedGroup`、`ResolvedItem`）。页内二级导航是 `SubNavigation`，面包屑是 `Breadcrumb` 与 `BreadcrumbItem` | [SDUI 的布局与导航](SDUI.md#布局与导航) |
| NoticeCopy | browser runtime 自建提示在一种语言下的全部文案，键是 `<组>-<项>`。首次 mount 按 `NoticeCopy::resolve(page)` 解析一份写到 page root，切换语言时按新语言再解析一份 | [LIVECELL 的内置提示的文案](LIVECELL.md#内置提示的文案) |
| NotificationDuration、NotificationTheme（SDUI 通知外观） | SDUI 轻提示 builder `Notification` 的两项设置：`NotificationDuration` 是自动消失前的存活时长，`Persistent` 只能由用户关闭；`NotificationTheme` 是通知列表的渲染配置，可调同时显示的条数，其余外观由主题槽位与样式表决定。与通知 plugin 的同名 trait 不同，见[多义词](#notification) | [SDUI 的反馈](SDUI.md#反馈) |
| OfflineNotice | SDUI 的断线提示条（class `kxed-offline-notice`，外层带 `data-livecell-offline`），已建立的连接断开超过 1 s 后由 runtime 显示、重连后收起；文案是 `sdui-offline` 与 `sdui-offline-detail`，按 page locale 解析。Fly 的 Panel 骨架已经放了一条 | [SDUI 的反馈](SDUI.md#反馈) |
| page root、page region | page root 是带 `data-livecell-page` 的 `<main>`，整个页面会话里不换，写着连接凭据、认证 guard（`data-livecell-guard`）与 runtime 内置提示文案；page region 是其中 `id="lc-{page}"` 的组件渲染区域，事件后的默认 morph 与站内导航替换的都是它 | [LIVECELL 第 6 节](LIVECELL.md#6-render-和-morph) |
| PageLanguage、Language | 取界面文案的唯一参数：page 协商出的 locale 加上应用装进 runtime 的目录。各种 ctx 实现 trait `PageLanguage`，ctx 之外的值类型是 `Language`；handler 参数 `RequestLanguage` 是包着 `Language` 的另一个类型 | [LIVECELL 的界面语言](LIVECELL.md#界面语言)、[SDUI 界面语言](SDUI.md#界面语言) |
| Pagination、PaginationState（分页） | SDUI 的分页组件：`PaginationState` 持有页码、每页条数与总数，`Pagination` 按它渲染页码序列（每一项是 `PageItem`），浏览器事件对分页的含义是 `PaginationEvent`，文案整组在 `PaginationTexts` | [SDUI 的分页](SDUI.md#分页) |
| Panel | Fly 的后台单元：一个路径前缀下注册页面与 Resource，生成侧栏导航与面包屑，在挂载、事件与只读查询前经 `PanelAccess` 重新授权，并带后台主题；文案目录经 `LivecellPlugin::with_messages` 接入，不属于 Panel | [FLY 的 Panel](FLY.md#panel) |
| RecordAudit、AuditStamp、FlyRecordAudit（Fly 审计） | Fly 写入时的操作者：Fly 不认识认证实现与 actor id 类型，宿主实现 `RecordAudit` 把可信 viewer 换算成 `AuditStamp`（操作者类型与 `AuditActorId`），换算失败时本次写入失败、不回落为 system；`FlyRecordAudit` 是 host adapter 的实现，viewer 带 guard 与 subject 时以它为准 | [FLY 的审计与软删除](FLY.md#审计与软删除) |
| Remount | Livecell owner 丢失 page 后，浏览器带 store 快照与表单脏值在新进程重新挂载页面 | [LIVECELL 第 8.3 节](LIVECELL.md#83-状态恢复) |
| Resource、ResourceContract | Fly 里一种业务记录的 CRUD 契约：应用实现 `ResourceContract`，显式给出列表、表单、详情、权限与 service 调用，Panel 据此生成列表、新建、详情与编辑四个页面。表单与表格不从模型元数据推断。`access` 返回 `ResourceAccess`（按 `ResourceOperation` 的 `List`、`Create`、`View`、`Update`、`Delete` 放行，默认什么都不放行），地址表是 `ResourceRoutes`（`base` 是列表页，其余三条由它派生）；自定义动作是 `ResourceAction`，作用范围 `ActionScope` 是页面、单条记录或批量，执行时的目标 `ActionTarget` 由页面核对记录范围后构造。父记录下的列表、新建、详情与编辑页由 `RelationPages` 注册 | [FLY 的 Resource 与页面](FLY.md#resource-与页面)、[自定义动作](FLY.md#自定义动作)、[关联 CRUD 页面](FLY.md#关联-crud-页面) |
| ResourceError、RecordError | Fly Resource 操作与 SDUI 表格取数各自的失败类型，可以互相转换：`ResourceErrorKind` 有 `NotFound`、`Denied`、`Invalid`、`Conflict`、`Unconfirmed`、`Failed`，`RecordError` 只分可重试、不可重试与无权。无权在 Fly 叫 `Denied`，在 runtime 与 SDUI 叫 `Forbidden`，见[多义词](#denied-与-forbidden) | [FLY 的界面语言](FLY.md#界面语言)、[SDUI 的表格](SDUI.md#表格) |
| Schema、Field、Action | SDUI 声明页面的三类节点：`Schema` 是按顺序排列的组件树，render 时用 `ClosureCtx` 求值；`Field` 是读写 field store 的输入字段，带校验、提交面规则与错误外壳；`Action` 是按钮或菜单项触发的服务端动作，可带确认与 modal 表单 | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值) |
| SchemaComponent、SchemaNode、PreparedField（schema 构件） | SDUI schema 的组成与渲染接口：任何能放进 `Schema` 的组件实现 `SchemaComponent`（按 `ClosureCtx` 渲染出 `Html`），树里的一个节点是 `SchemaNode`，`IntoSchema` 把 `Schema` 或闭包转成按 ctx 现场给出 schema 的 `SchemaSource`，runtime 的 `RenderCtx` 经扩展 trait `SchemaRender` 求值产品组件。字段的通用层由 `AsField` 读取，一次渲染中已解析的字段是 `PreparedField`，外壳排版是 `FieldChrome`，label 与控件周围的八个内容槽是 `FieldSlots`；`LiveBinding` 声明字段回传服务端的事件与防抖，`Dehydrate` 声明提交面，`TextTransform` 是提交前的大小写归一，`StateAttributes` 与 `StateAttrs` 让指示器跟随 `StateTrigger` 给出的连接态显隐。主题相关的取值有语义色 `Color`、控件外观 `Variant`（`Filled`、`Outlined`、`Ghost`、`Light`）、图标位置 `IconPosition`、配色偏好 `ThemeMode`、主题槽位 `ElementKind` 与选择类控件种类 `ChoiceControlKind` | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值)，自定义字段见 [LIVECELL-COMPONENT 第 3 节](LIVECELL-COMPONENT.md#3-自定义-field)、主题槽位见 [第 8 节](LIVECELL-COMPONENT.md#8-elementkind-主题槽位) |
| Select、Checkbox、Radio、TagsInput（选择器字段） | SDUI 从选项里取值的字段：`Select`（选项 `SelectOption`）、`Checkbox`、`CheckboxList`（`CheckboxOption`）、`Radio`（`RadioOption`）、`Toggle`、`ToggleButtons`（`ToggleButtonOption`）、`SegmentedControl`（`SegmentedOption`）、`Chip` 与 `ChipGroup`（`ChipOption`）、`Rating`、`Slider`、`ColorPicker`、`Autocomplete`（`AutocompleteOption`）、`Cascader`（`CascaderOption`）、`TreeSelect`、`Transfer`（`TransferItem`）、多值标签 `TagsInput`、提及 `Mentions`（`MentionOption`，光标处的查询是 `MentionQuery`）；选项在多列栅格里的填充顺序是 `GridDirection` | [SDUI 的选择器字段](SDUI.md#选择器字段)、[Rating、SegmentedControl 与 Chip](SDUI.md#ratingsegmentedcontrol-与-chip)、[树与 TreeSelect](SDUI.md#树与-treeselect) |
| Size、TableDensity（尺寸与密度） | `Size` 是全部 SDUI 组件共用的四档 `Xs`、`Sm`、`Md`、`Lg`，写成 `data-kxed-size`，`Md` 不写；`Xs` 只在控件高度上比 `Sm` 小，其余与 `Sm` 同档；Modal 与 Drawer 的宽度阶梯 `OverlaySize` 写成 `data-kxed-overlay-size`，不改容器里控件的档位；`TableDensity` 是表格行高的 `Large`、`Middle`、`Small` 三档，缺省 `Middle`，写进 URL 与 `data-density` | [SDUI 的尺寸体系](SDUI.md#尺寸体系) |
| TableFilter、SelectFilter、LightFilter（筛选器） | SDUI 表格与独立筛选区的筛选器：`TableFilter` 是筛选器的合同，一次渲染的已解析态是 `PreparedFilter`；内置有下拉 `SelectFilter`（选项 `FilterOption`）、三态 `TernaryFilter`（真、假、全部）、日期区间 `DateRangeFilter` 与收一个 Schema 的 `CustomFilter`。筛选区排布是 `FiltersLayout`，文案整组在 `FilterTexts`；不挂表格的独立筛选区有一行浮层的 `LightFilter` 与栅格查询表单 `QueryFilter`，状态是复用表格 URL 编码的 `FilterState` | [SDUI 的表格](SDUI.md#表格) |
| TableState、TableQuery、RecordSource（表格状态与取数） | `TableState` 持有表格的查询、上一次成功取回的一页记录和加载状态 `LoadStatus`（`Idle`、`Loading`、`Ready`、`Failed`）；`TableQuery` 是全部进 URL 的搜索、排序 `TableSort`（方向 `SortDirection`）、分组 `TableGroup`、分页 `TablePagination` 与筛选，URL 里占用的键是 `TableUrl`，向浏览器开放哪些查询由 `TableCapabilities` 决定。`RecordSource` 是取数的唯一入口，`SharedRecordSource` 包着它供 `TableState` 共享，已有异步查询时用 `record_loader` 把闭包包成 `RecordLoader` 再装进 `SharedRecordSource`，常驻内存的小数据集用 `MemoryRecords`；一次取数的结果 `RecordPage` 带记录、总数、游标 `PageCursors` 与组边界 `RecordGroup`，整行点击行为是 `RecordLink`。浏览器事件对表格的含义是 `TableEvent`，行内编辑是 `TableEdit`，行重排是 `TableReorder` | [SDUI 的表格](SDUI.md#表格) |
| TenantRoles、TenantRole、Operators（租户角色与运维范围） | `TenantRoles` 是应用的租户角色清单，按权限从高到低排列，`TenantRole::manager` 是能管成员的管理员角色，`.label(..)` 给页面上显示的角色名；`Operators::new(tenant, roles)` 是运维范围（运维租户与运维角色）。两者分别经账户 plugin 的 `with_roles::<R>()` 与 `with_operators(..)` 登记，成员页、用户管理页、`fly member` 命令与 `FlyAdmin` 读同一份，`FlyAccounts::operators()` 读回运维范围 | [FLY 的内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)，代登录者写入的判定见 [FLY 的参考实现](FLY.md#参考实现-seaormaccountservice) |
| TenantSwitcher | SDUI 的租户切换下拉，列出 `ViewerProfile` 里的成员租户、高亮当前租户。条目去向分导航式（只改地址）与提交式（`submit_to(TenantSubmit)`，POST 表单变更身份）；Fly 的切换器链到 `{base}/tenant` 的确认页，由账户 service 变更 `Viewer::tenant()`。它不建立数据隔离，隔离见[多义词](#tenant) | [SDUI 的页面文案与 Document](SDUI.md#页面文案与-document)、[FLY 的 Panel](FLY.md#panel) |
| TextInput、Textarea、NumberInput（输入字段） | SDUI 直接键入取值的字段：`TextInput`、`Textarea`、`NumberInput`、按掩码输入的 `MaskInput`、逐格输入验证码的 `PinInput`（每格字符集 `PinInputType`），不渲染控件、只带值的 `Hidden`，以及只展示一段说明的 `Placeholder` | [SDUI 的 Schema 与求值](SDUI.md#schema-与求值)、[PinInput 与 MaskInput](SDUI.md#pininput-与-maskinput) |
| Tree、TreeNode、TreeState（树） | SDUI 的通用树组件：数据与交互状态在 `TreeState`，`Tree` 只放展示选项；节点是 `TreeNode`（`children` 为 `None` 表示懒加载），懒加载经 `TreeLoader` 取子节点、失败给出 `TreeError`；浏览器事件的含义是 `TreeEvent`，拖拽移动是复核过的 `TreeMove`（落点 `DropPosition`：`Before`、`After`、`Inside`），勾选联动的结果是 `TreeCheckState`，值里放哪些勾选节点由 `ShowChecked`（`All`、`Parent`、`Child`）决定 | [SDUI 的树与 TreeSelect](SDUI.md#树与-treeselect) |
| UploadHandler | `kxed_livecell::UploadHandler`：Livecell 文件上传的存储边界，应用经 `LivecellPlugin::with_upload_handler` 注入，收到一次上传的 `UploadRequest`，把浏览器上传的原始字节写进本地磁盘或对象存储并返回 `UploadedFile`，`on_discard` 回收上传成功却没用上的文件；官方实现是 `ObjectStoreUploads::handler()`。N>1 部署要写全集群可读的共享存储 | [LIVECELL 的 Transport 合同](LIVECELL.md#4-transport-合同)，共享存储见 [LIVECELL 第 8 节](LIVECELL.md#8-多进程与部署) |
| Viewer、RequestViewer | `Viewer` 是 Livecell 运行时交给组件与 service 的可信访问者身份，不能由表单或事件里的字段构造。页面之外的 JSON handler 写参数 `RequestViewer`，规则与首屏相同，`&viewer` 直接传给要 `&Viewer` 的 service。两者与 `Identity` 的分工见[平行类型](#平行类型) | [FLY](FLY.md#resource-与页面)、[LIVECELL 的页面之外的界面语言](LIVECELL.md#页面之外的界面语言) |
| ViewerProfile | 顶栏与账户组件显示的访问者资料：显示名、头像、角色与租户列表，只用于显示，不参与授权。组件读 `ctx.viewer_profile()`，Fly 下唯一来源是 `PanelAccess::profile`；与 `AccountProfile` 不是同一个类型，见[平行类型](#平行类型) | [SDUI](SDUI.md#页面文案与-document)、[FLY 的 Panel](FLY.md#panel) |
| ViewState、StatusView、ResultView | 一块内容区的结论与呈现：组件在 `mount` 或 event 里得出 `ViewState`（`Ready`、`Loading`、`Empty`、`Error`、`Forbidden`、`NotFound`），`StatusView` 按它分别渲染内容、加载、空态或结果页，`ResultView` 是带状态、标题与出路的结果页。空态与读取失败、权限拒绝互不冒充 | [SDUI 的反馈](SDUI.md#反馈) |
| 界面语言（page locale） | 页面 mount 时在 `i18n.supported` 里协商一次、随 page 保存的语言，页面上的全部文案都按它取；协商顺序以主文档为准 | [LIVECELL 的界面语言](LIVECELL.md#界面语言)、[LIVECELL 的内置提示的文案](LIVECELL.md#内置提示的文案)、[FLY 的界面语言](FLY.md#界面语言) |
| 内置提示文案 | browser runtime 自己弹出的提示（page 失效、离开未保存表单、动作批次超限、命令失败与仍在等待等）用的文案。`Layout::document` 把每一项写成 page root 上的 `data-livecell-<组>-<项>` 属性，FTL key 是 `livecell-<组>-<项>`；改全站文案在应用目录里写同名 key | [LIVECELL 的内置提示的文案](LIVECELL.md#内置提示的文案) |
| 派生校验 | `Validator::from_schema`：按 schema 收集渲染一遍，取回实际渲染的字段集合作为服务端校验范围。一条 `Rule` 同时决定映射成哪些 HTML 约束属性、服务端怎么判定和失败文案，写在字段旁边，用 `message` 覆盖单条文案 | [SDUI](SDUI.md#校验与提交面) |
| 输入非法 | Fly 的 `ResourceErrorKind::Invalid`：改了输入才会成功，不可重试，与冲突和存储故障分开；service 的写法 `ResourceError::validate` 以主文档为准 | [FLY](FLY.md#resource-与页面) |
| 提交面 | `Dehydrator` 产出、交给 Resource `create` 与 `update` 的数据。默认从表单派生，只含白名单字段 | [SDUI](SDUI.md#校验与提交面) |
| 开通租户（provision_tenant） | 建一个新租户并把一个已有用户设为它的第一个管理员，两步在一个事务里提交。方法是 `AccountAdmin::provision_tenant` 与 `FlyAdmin::provision_tenant`，审计动作是 `tenant.provision`，用户管理页页头的按钮也叫「开通租户」；只建租户、不加成员的是 `create_tenant`（`tenant.create`） | [FLY 的账户与会话](FLY.md#账户与会话) |
| 用户管理页、账户页 | 用户管理页是运维用的全站 `UsersResource`，即导航上的「用户」，代码、类型、文案 key（`fly-users-*`）与地址都用 user；账户页只指登录者自己的 `/account` 页面（改资料、改密与两步验证），不指用户管理页 | [FLY 的内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)，账户页见 [FLY 的账户与会话](FLY.md#账户与会话) |
| 账户菜单（UserMenu、AccountLinks） | `UserMenu` 是 SDUI 的用户菜单下拉；Fly Panel 的缺省账户菜单由它与本表的 TenantSwitcher 组成，链接来自 `PanelAccess::account_links` 给出的 `AccountLinks`。顶栏条目写 `Panel::topbar_item(\|ctx, topbar\| ..)`，闭包的 `TopbarCtx` 带页面 viewer、mount 时取到的展示资料与带查询串的本页地址；缺省菜单的开关与组合以主文档为准 | [FLY 的 Panel](FLY.md#panel) |

## 部署与运维

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| admission | 接纳：在有界容量内决定是否收下一个请求、连接、Task 或帧，收不下时同步拒绝而不排进无界队列 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| app.key、app.previous_keys | 加密、签名 URL、签名 token 与 signed、private cookie 共用的应用密钥，标准 base64、解码后至少 64 字节；轮换时新 key 写进 `app.key`、旧 key 放进 `app.previous_keys`。集群内每个进程必须取同一组值，否则一台签发的内容在另一台验不过 | [crypto README](../crates/core/src/crypto/README.md)，集群一致键见 [CONFIGURATION](CONFIGURATION.md#集群一致键) |
| backend | `session.backend`、`cache.backend`、`security.rate_limit.backend`：缺省 `memory`（进程内），要共享就显式写 `redis`，并编入对应的 Redis 后端 feature（`session-redis`、`cache-redis`、`security-redis` 或 `cluster-backends`）、给出 `redis.url`；`session.backend` 另可写 `database` | [SCALING](SCALING.md#扩容前后对照) |
| bootstrapping | 进程第一次成功刷新放置租约之前的状态。这期间调用方等待首次视图就绪，不立即失败 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| capability preset | 用 `server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled` 三个开关组合出的进程角色，例如 public 或 background。不是 API 或枚举 | [SPEC 第 10.3 节](SPEC.md#103-配置派生能力) |
| config check | 发布前预检的离线命令 `./app config check`：只加载并校验 serve 会用的配置、打印报告后退出，不启动监听；报告与退出码只在主文档维护 | [CONFIGURATION](CONFIGURATION.md#配置预检) |
| degraded | 放置面暂时不能决定 owner 的状态，原因取 `empty`、`over_limit`、`quorum`、`quorum_undersized`。degraded 期间不发放新归属 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| expected_nodes | `fabric.placement.expected_nodes`，部署声明的集群规模。没有显式 quorum 时 quorum 取 `expected_nodes / 2 + 1`；seeds 非空而两项都没给时启动失败 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| Hello version | Fabric 连接最先交换的 wire 版本号（`kxed_fabric::HELLO_VERSION`）。版本不同的进程互相丢弃 gossip、建不成 session，组不成集群；跨越它的升级与回退都整批替换，不能滚动 | [deploy 的回退到上一版 binary](../deploy/README.md#回退到上一版-binary)，握手见 [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| lease | 租约。Resident 放置的进程租约按 `residents.placement.lease_duration` 过期，冻结的进程据此自然失去资格；持久 Task 的领取也由存储租约保护 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| primed | 进程已经算出过第一份放置视图。未 primed 的进程处于 bootstrapping | [RESIDENT 第 9 节](RESIDENT.md#9-指标) |
| PSK | `fabric.psk`，全集群共享的预共享密钥，至少 32 字节；Fabric TCP 的 Noise 握手与 record 层、gossip 的 AEAD 封装都由它派生密钥，端点不全在回环时必须配置。集群只有组 PSK，没有单节点身份 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#fabricpsk-提供什么) |
| psk_accept | `fabric.psk_accept`，只用于接收的第二把钥。PSK 按三阶段滚动轮换时用它让新旧两组进程互通，发送一律用 `fabric.psk` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#密钥轮换) |
| quorum | 放置视图生效所需的指纹一致成员数（含本机），缺省由 `expected_nodes / 2 + 1` 推出，也可用 `fabric.placement.quorum` 显式给出。必须是活节点数的多数派 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| readiness | `/readyz` 的判定：listener 与运行时可接流量、plugin health 与应用的 [`App::health_check`](#后端能力) 通过、放置面没有持续 degraded；承载 Resident 的进程还要求接管门控至少放行过一次，之后锁存 | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| seeds | `fabric.seeds`：其他进程的 gossip 地址列表，gossip 端口缺省是 cluster 端口加 1。非空时进程按集群成员启动，要求给出 `expected_nodes`，并对进程内数据面做集群判定 | [上手教程的跑多进程](guide/10-cluster.md) |
| takeover settled | 接管门控已放行，`kxed_placement_takeover_settled` 为 1。承载 Resident 的进程在它第一次为 1 之前 `/readyz` 返回 503（`resident takeover pending`），之后锁存 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| tasks.cron.generation | `App::cron` 声明代次的覆盖值（`KXED__TASKS__CRON__GENERATION`，缺省 0 取构建时刻）。日常发布不用设，只在回退后要让旧声明重新生效时配成回退时刻的 unix 秒，再次发布前删掉。与 Fabric 的 generation 同词不同义，见[多义词](#generation-与代次) | [上手教程的更换或取消计划](guide/05-cron.md#更换或取消计划) |
| TaskSettings、ResidentSettings（运行期设置） | 由 `tasks.*` 与 `residents.*` 配置推出、校验过的运行期参数，没有 `Deserialize`：`TaskSettings` 违反约束时返回 `TaskSettingsError`（违反的规则是 `TaskSettingRule`），`ResidentSettings` 返回 `ResidentSettingsError`（`ResidentSettingRule` 与界限 `ResidentSettingBound`），字段名由宿主映射回配置键、消息不回显配置值；`ResidentCallRetry` 是 Resident 调用在 `Unavailable` 上的自动重试预算 | [RESIDENT 第 8 节](RESIDENT.md#8-配置)、[第 4.1 节](RESIDENT.md#41-框架级有界重试)，命名见 [NAMING 第 2 节](NAMING.md#2-公开类型与-trait) |
| trusted_proxy | 请求来源的采信策略。`security.trusted_proxy.policy` 取 `unset`、`peer` 或 `forwarded_headers`，业务端口离开回环时必须显式写；`security.trusted_proxy.cidrs` 列出多层可信代理的网段。还原出的地址就是 handler 的 [`ClientIp`](#后端能力)，是唯一的客户端地址，见 [客户端 IP](guide/15-tls-grpc.md#客户端-ip) | [SECURITY](../SECURITY.md)，键见 [CONFIGURATION](CONFIGURATION.md) 的 `security.trusted_proxy.*` 两行 |
| 代次（多义） | 三个不同的概念：Fabric 的进程身份 generation、Cron 计划的 incarnation 与 `App::cron` 声明的代次（`tasks.cron.generation` 可覆盖）。日志与配置里的 `generation` 按出处区分，分条见[多义词](#generation-与代次) | [上手教程的更换或取消计划](guide/05-cron.md#更换或取消计划) |
| 离线命令 | 只读编进 binary 的声明与配置、不启动 plugin 的运维命令，例如 `about`、`routes`、`config check`、`event list` | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| 启动档命令 | 没写 `#[command(offline)]` 的运维命令，缺省就是这一档，例如 `task dead list`、`migrate up`：在服务进程的同一份配置上关掉执行面，启动全部 plugin 后执行命令体，再停机。与离线命令相对，执行它的进程是命令进程 | [SPEC 第 2.1 节](SPEC.md#21-命令进程) |
| 命令进程 | 执行启动档命令的进程：同一份配置改写执行面后启动全部 plugin，不领 Task、不扫 Cron、不承载 Resident、不加入集群，执行完停机；plugin 经 state `CommandProcess` 识别它 | [SPEC 第 2.1 节](SPEC.md#21-命令进程)，写法见 [运维命令教程](guide/09-commands.md#命令进程里各能力的结局) |
| 活进程上限 | 放置面最多 32 个活进程。超过时 Resident 与显式内存 Cron 拒绝新的激活，其余协议面照常服务 | [SCALING](SCALING.md#32-个活进程上限) |
| 接管门控 | 新 owner 冷激活 Resident 前的等待：完成与前任的 release 握手，或等满接管跨度（见第三节 takeover window、接管跨度）。门控第一次放行即 takeover settled | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 进程内数据的位置 | plugin 报告自己的数据存在进程内还是全集群共享，集群判定据此在带 seeds 启动时拒绝启动、运行期才发现时写 warn 并置 gauge：cache 的 `CacheLocality` 与 `CacheScope`，session 的 `SessionStoreLocality` 与 `SessionStoreScope`，Livecell 上传的 `UploadLocality`（`ProcessLocal` 在集群里被拒绝，`Unspecified` 告警） | [SCALING 的进程内数据的判定](SCALING.md#进程内数据的判定)、[CONFIGURATION 的进程内数据面的集群判定](CONFIGURATION.md#进程内数据面的集群判定) |
| 进程内承认 | `fabric.allow_process_local` 列出的数据（`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`）：承认集群里它们按进程各存一份。未列出而落到进程内实现时，带 seeds 启动的进程拒绝启动 | [SCALING](SCALING.md#进程内数据的判定) |
| 配置段类型（`*Config`） | 实现或 derive `ConfigSection` 的类型，一个类型对应一段配置键，嵌套子表各有一个类型，取值与缺省只在 CONFIGURATION 维护：auth 的 `AuthConfig`、`AuthGuardConfig`、`GuardPathConfig`、`PasswordConfig`、`StatefulAuthConfig`、`JwtConfig`、`JwtKeyConfig`、`IdentityClaimConfig`；authz 的 `AuthorizationConfig`；cache 的 `CacheConfig`、`CacheRedisConfig`；http-client 的 `HttpClientConfig`；i18n 的 `I18nConfig`；notify 的 `NotifyConfig`；object-store 的 `ObjectStoreConfig`、`S3Config`、`LocalStoreConfig`；openapi 的 `OpenApiConfig`；redis 的 `RedisConfig`、`RedisReplicaConfig`；seaorm 的 `DatabaseConfig` 与具名连接 `NamedConnection`；search 的 `SearchConfig`、`AnalyticsConfig`、`ClickHouseConfig`、`ClusterConfig`、`MeilisearchConfig`、`TypesenseConfig`、`LakeConfig`；security 的 `SecurityConfig`、`CorsConfig`、`CsrfConfig`、`RateLimitConfig`、`RouteRateLimitConfig`、`SecurityHeadersConfig`、`TrustedProxyConfig`；session 的 `SessionConfig`、`SessionCookieConfig`、`SessionMemoryConfig`、`SessionAnonymousConfig`；templates 的 `TemplatesConfig`；presence 的 `PresenceConfig`；Livecell 的 `LivecellConfig`、`AssetConfig`、`ForwardConfig`、`LivecellCookieConfig`、`RecoveryConfig`、`ObjectStoreUploadConfig` 与 Fly 账户的 `FlyAccountConfig` | [CONFIGURATION 的配置键](CONFIGURATION.md#配置键)、[可选 feature 的配置](CONFIGURATION.md#可选-feature-的配置)，命名见 [NAMING 第 2 节](NAMING.md#2-公开类型与-trait) |
| 配置取值类型 | 配置段里的枚举与子结构：后端选择 `CacheBackendKind`、`RateLimitBackendKind`、`SessionBackendKind`（`memory`、`redis` 与 session 的 `database`）、`SearchEngineKind`；采信策略 `TrustedProxyPolicy`（`unset`、`peer`、`forwarded_headers`）；auth 的缺省路径策略 `AuthPolicy`（`Anonymous`、`Required`）、JWT 算法 `JwtAlgorithm` 与密钥格式 `JwtKeyMaterial`（`HmacBase64`、`Pem`）；authz 的策略行 `PolicyRule`、`GroupingRule`、`ObjectMatch`、`PolicyAction`、`PolicyEffect`（`Allow`、`Deny`）与 `PolicyPrincipal`（`Identity`、`Role`、`Permission`）；session 的 `SessionExpiry`（`OnSessionEnd`、`OnInactivity`、`AtUnixTimestamp`）、`SameSiteConfig` 与 cookie 密钥 `CookieProtection`；seaorm 的 `SlowStatementLevel` 与 `SqliteJournalMode`；search 的 `RefreshSetting` 与 `TextMatchSetting`；Livecell 的三态开关 `LivecellSwitchMode`（`Auto`、`On`、`Off`） | [CONFIGURATION 的配置键](CONFIGURATION.md#配置键) |
| 运维端口 | `server.management.bind`：`/healthz`、`/readyz`、`/metrics` 只在这里应答，`stat --remote` 读的 `/stat` 只挂在这里；业务端口离开回环时必须配置 | [deploy](../deploy/README.md#运维端口) |
| 指标句柄与快照 | plugin 在 start 时发布到 AppState、由 host 的固定 renderer 输出的计数句柄：`AuthMetrics`（结果 `AuthOutcome`）、`AuthorizationMetrics`（结果 `AuthorizationOutcome`）、`SecurityMetrics`（拒绝原因 `SecurityRejectReason`）、`SessionMetrics`；`*MetricsSnapshot` 是同一份原子计数的类型化只读视图，供测试与 host 做值断言：`EventMetricsSnapshot`、`ResidentMetricsSnapshot`、`PlacementMetricsSnapshot`、`LivecellMetricsSnapshot`。字段名跟随指标名 | [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span)，Resident 指标见 [RESIDENT 第 9 节](RESIDENT.md#9-指标) |
| 执行信封格式（ENVELOPE_FORMAT） | Task 记录里执行信封首字节的格式号（`kxed_task::storage::ENVELOPE_FORMAT`）。binary 读得懂本格式与前一个格式，读不懂的记录不执行、不结算，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}`；格式变化的发布整批替换 | [deploy 的回退到上一版 binary](../deploy/README.md#回退到上一版-binary)，记录格式见 [Task 存储合同](../capabilities/task/STORAGE.md) |

## 框架内部机制

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| accepting | 本进程仍是有效的执行与放置成员。经 gossip 发布，plugin drain 全部结束时才变为假 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| AckBatch | Fabric 对 `tell_acked` 的批量确认，只证明帧已进入对端 mailbox，不证明 handler 已执行 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| ask、tell | Fabric 的两种发送原语。ask 等待一次应答，tell 只投递不等结果；都不进入 `kxed::prelude` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| assembly | 把 capability 与 plugin 装进同一个 `PluginManager` 的组合方式。facade 的 `App::new()` 是私有默认 assembly，应用也可以直接依赖各 crate 自己组装。`TaskPlugin`、`ResidentPlugin`、`EventPlugin`、`PresencePlugin` 是默认 assembly 无条件注册的四个 capability Plugin，facade 自动接入，direct assembly 要显式注册 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| ClientMessage、ServerMessage（Livecell wire） | 浏览器 runtime 与服务端之间的消息：浏览器发 `ClientMessage`（种类 `ClientKind`：`Connect`、`Event`、`Query`、`Navigate`、`Drop` 与重挂），其中的字段写入是 `ComponentUpdate`、动作调用是 `ComponentCall`，经 runtime 限额校验后成为 `DecodedMessage`；服务端回 `ServerMessage`，带 morph、`Effect` 与浏览器事件 `Dispatch`，`handle_encoded` 的结果是已编码的 `EncodedResponse`。服务端终结的命令错误是 `CommandError`，解码失败是 `ProtocolError`，触发重挂的宿主证据是 `RemountReason`（`Gone` 或 `Unavailable`）；元素上的事件名是 `DomEvent`，声明的动作参数 `EventAction` 保持为数据，不当成 JavaScript 执行 | [LIVECELL 第 5 节](LIVECELL.md#5-wire-protocol) |
| ClusterRelay、SessionRelay、RelayFrame（Livecell 跨节点扇出与转交） | engine 不认识节点与 wire，跨进程部分交给宿主闭包：`ClusterRelay` 把服务端主动推送的载荷 `RelayFrame`（一次 `EffectDelivery` 连同它的 assets）扇出到其余 live 节点，目标 `RelayTarget` 是 `Topic` 或 `All`；`SessionRelay` 把会话操作单跳转交给持有进程，返回 `SessionFuture`。`LivecellRuntime::publish` 送到订阅页的消息是 `TopicMessage` | [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| ComponentBox、ComponentOperation（Livecell 组件调度） | runtime 持有页面组件的方式：`ComponentBox` 是装箱后的组件，方法与 `LiveComponent` 一一对应，Fly 的 Panel 与关系页这类组合页面也持有它；一次事件的操作是 `ComponentOperation`（字段 `Update` 或动作 `Call`），组件方法返回的装箱 future 是 `ComponentFuture` | [LIVECELL-COMPONENT 第 11 节](LIVECELL-COMPONENT.md#11-数据与生命周期) |
| ConnectOutcome、MountedPage、Remounted（Livecell 会话接入） | runtime 交给宿主的接入结果：首屏 mount 得到 `MountedPage`（失败是 `MountError`），WebSocket 握手得到 `ConnectOutcome`，`Attached` 带 `ConnectedPage`（page、session、首个响应与推送接收端，推送项是 `SessionPush`），`Remount` 带一条合成响应；重挂的结果是 `Remounted`，`session_changed` 为真时宿主必须覆盖浏览器 cookie | [LIVECELL 第 4 节](LIVECELL.md#4-transport-合同)、[第 8.3 节](LIVECELL.md#83-状态恢复) |
| ConnMap、FrameSink、PresenceHandler（Presence 宿主接口） | Presence 与 host 连接之间的接口：`ConnMap` 是 uid 到本机连接的分片表，`FrameSink` 是 host 为每条本机连接实现的发送端，收 `ClientFrame`，发送失败是 `FrameSendError`；帧的 JSON 形式按需生成并缓存在 `EventFrameState`，转换失败是 `FrameJsonError`，`FrameValidator` 按连接的 wire 形式（二进制或 WebSocket）在投递前校验帧并算出字节数，不通过是 `FrameDeliveryError`，`FrameRetentionLease` 在帧被连接持有期间占住留存字节额度；`PresenceHandler` 是挂在 Fabric mailbox 上的 Presence 入站处理器 | [kxed-presence README](../capabilities/presence/README.md#成员跟踪)、[SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| credit | Fabric 每个 session 的发送信用，窗口 256 条。无信用时 tell 立即返回 `Busy` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| CronPlacement、CronOwnership（显式内存 Cron 的归属 SPI） | `kxed-task` 不认识 `NodeId` 与 HRW，显式内存模式下每条计划归谁由 facade 注入的 `CronPlacement` 判定，结果是 `CronOwnership`（`Owned`、`Foreign`、`Unavailable`）；N=1 的缺省实现 `LocalCronPlacement` 恒为 owner。交接已见 occurrence 的 `send_seen_handoff` 返回 `CronHandoffFuture`，失败是 `CronHandoffError`，取消与 resume fence 的一轮扇出是 `CronRound`（`CronRoundFuture`），宣告计划的应答是 `CronAnnounceFuture`；应答字节都由 `kxed-task` 自己解码 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)、[第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| Departing | 进程优雅退出时在关闭 Fabric session 前发出的控制帧，对端据此确认它已主动离开 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| EventOn、EventCodecRegistration（Event 登记项） | `#[event]` 与 `#[on]` 展开时提交到 inventory 的登记项，应用不直接写：`EventCodecRegistration` 是一个 Event 的名字、codec 与转 JSON 函数（`EventJsonResult`），`EventOn` 是一个订阅者，投递方式 `OnDelivery` 是 `Once`、`EveryProcess` 或 `Durable`，调用桥 `OnCall` 返回 `OnFuture`，结局 `EventOnOutcome` 是 `Handled`、`DecodeRejected` 或带 `class()` 的 `Failed`；durable 订阅的持久名字登记是 `DurableOnName`，投递所在 Task 的上下文以 `DeliveryTask` 透传。跨进程 Event 帧解码后是 `EventFrame`，超限或编解码失败是 `EventWireError` | [DESIGN 第 4.2 节](DESIGN.md#42-event-和-on)、[SPEC 第 7.9 节](SPEC.md#79-event) |
| Fabric | 进程之间的内部传输底座，负责成员、session、本机投递与放置视图。不是 Plugin，也不是业务 API | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| generation | 进程身份的代次。同一 `NodeId` 重启后 generation 变化，旧代次的帧与结算不再生效 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| HRW | Rendezvous Hashing：在候选集上对 key 逐个打分，最高分者为 owner。加入一个节点只迁移约 `1/N` 的 key，没有全局选主 | [RESIDENT 第 5.1 节](RESIDENT.md#51-候选集与-hrw) |
| incarnation | Cron 计划的代次。同内容重建复用 id 但取得新代次，旧代次的取消与宣告只作用于自己 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| LivecellForward、LivecellInbound（Livecell 跨节点转发） | host adapter 的跨节点转发：`LivecellForward` 是接入进程侧的转发器，经 host 注入的 mesh 投递，N=1 与 N>1 走同一条代码路径；`LivecellInbound` 是持有进程侧的入站路由，只在 forward 开启时注册，处理函数返回 `InboxFuture` | [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| membership | 经 chitchat gossip 维护的活进程集合，与 TCP session 状态分离 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| mesh | 活进程之间两两一条 TCP session 构成的网络 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| NavigationAuthorizer、TopicAuthorizer（Livecell 宿主授权） | 不经过 HTTP router 的入口由宿主重新裁决：`NavigationAuthorizer` 对 navigate、remount 与已打开页面上的命令（`AuthorizeReason` 的 `Navigate`、`Remount`、`Command`）按 `NavigationAuthorizeRequest`（路径、查询串、viewer）给出 `NavigationDecision`（`Allow`、`Deny`、要求整页加载的 `Reload`，或授权后端暂时不可用、按可重试 Busy 回复的 `Unavailable`）；`TopicAuthorizer` 判断 viewer 能否订阅某个 topic | [LIVECELL 第 9 节](LIVECELL.md#9-安全合同) |
| PageAddressing、LocalAddressing（page token 归址） | page 与 session token 的生成委托给宿主：`PageAddressing` 是归址策略，facade 注入的实现把节点 tag 写进 token，供 Pinned 精确查找；未注入时用 `LocalAddressing`，产出不带节点 tag 的随机 token。取不到随机数或宿主暂时不可用时返回 `AddressError` | [LIVECELL 第 8.1 节](LIVECELL.md#81-状态位置与-pinned-归址) |
| Pinned | Livecell page 的放置方式：page token 里带铸造进程的 tag，只做精确查找，不随成员变化重新打分 | [LIVECELL 第 8.1 节](LIVECELL.md#81-状态位置与-pinned-归址) |
| record 层 | Fabric TCP 在 Noise 握手之后的加密层：每条 record 是 u16 长度加 AES-256-GCM 密文，两个方向各用从 0 起的 nonce 计数器 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#安全与可观测性) |
| ResidentCall、ResidentRegistration（Resident 登记与 wire） | `#[resident]` 与 `#[handles]` 展开的内部结构，业务不直接构造：`ResidentCall` 是消息键加 CBOR 消息体，`ResidentReply` 是编码后的应答，`ResidentMessage` 是一种消息对一种 Resident 的编码合同；`ResidentRegistration` 与每个 `impl Handles<M>` 的 `MessageHandlerRegistration` 提交到 inventory，`HandlesAttribute` 是宏用的标记 trait，启动期校验失败是 `ResidentRegistrationError`，冲突报错用 `DeclaredResident` 写出两处声明的位置。跨进程帧有调用帧 `ResidentCallFrame` 与应答 `ResidentCallReply`（`NotOwner` 让调用方重定向），以及 release 握手的 `ResidentReleaseFrame`、`ResidentReleaseReply` 与四种结局 `ResidentReleaseOutcome`；有界编解码失败是 `WireError` | [RESIDENT 第 4 节](RESIDENT.md#4-调用语义)、[第 6 节](RESIDENT.md#6-接管门控) |
| Seen window、tombstone | 显式内存 Cron 的去重窗口与已取消代次的记录，二者都有界 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| session（Fabric） | 一对活进程之间的一条多路 TCP 连接，承载 tell、ask、Reply 与控制帧 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| takeover window | `max(lease_duration + claim_grace, 1s)`，release 握手结论的有效期 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| TaskControlAdapter、TaskOwnerTag（Task 跨进程控制面 SPI） | 按 id 读状态、读结果与取消（`TaskControlOperation` 的三种操作各占一个 wire kind）要问到 owner 进程，由 facade 注入的 `TaskControlAdapter` 路由，请求与应答都是 `kxed-task` 自己编解码的不透明字节；单目标投递返回 `TaskControlFuture`，扇出是 `TaskControlFanout`，每个成员的结果 `TaskControlReply` 是 owner 标识 `TaskOwnerTag`（facade 装进 `NodeId` 的 16 字节）加应答字节或 `TaskControlUnreachable`（`NotDelivered` 或 `Indeterminate`）。N=1 的缺省实现是 `LocalTaskControlAdapter`，facade 注入时用包装 `InstalledTaskControlAdapter` | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| TaskPlugin、Tasks、TaskRegistration（Task 声明登记） | 默认 assembly 注册的 `TaskPlugin` 管理队列、runner、Cron owner、root coordinator、结果账本与准入闸门；`#[task]` 展开时提交 `TaskRegistration` 到进程级声明集 `Tasks`，`validate_registry` 首次访问时拒绝保留键、重复名字或 wire 键与非法 Cron 声明，声明层面的失败留存提示是 `RetentionWarnings` | [DESIGN 第 10 节](DESIGN.md#10-task-实现)、[SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| TaskRegisterError、TaskRegistryError | `kxed-task` 的两个注册错误，facade 不导出，都在启动时报出：`TaskRegisterError` 是 `TaskRegistration::register`（`TaskRegister` 函数）往 service 里登记单个 Task 类型的失败，`TaskRegistryError` 是校验全部 `TaskRegistration` 的失败（重复名字、wire 键冲突、保留键），登记失败作为它的 source | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| TaskRouteAdapter、TaskRoute（Task 执行路由 SPI） | `kxed-task` 不依赖 Fabric，Task 去哪个进程执行由 facade 注入的 `TaskRouteAdapter` 决定：`route(affinity)` 返回 `TaskRoute`（`Local`、`Remote` 或按亲和的 `Affine`，都不携带 `NodeId`），远端执行收 `RemoteExecuteRequest`、返回 `RemoteExecuteFuture`，应答 `RemoteExecuteReply` 是成功、业务错误、Reduce 结果、超限、编解码失败、panic、`Rejected(RemoteRejection)`（handler 一次也没有运行）、`Aborted`、`Interrupted`（接收端停机打断或首次核对租约时存储不可用，结果未知，持久任务不计这次 attempt）或 `InputUnreadable`（接收端解不开输入，按 `NotExecuted` 交给 `RetryPolicy`），coordinator 侧的失败分类是 `RemoteExecuteError`。N=1 的缺省实现是 `LocalTaskAdapter`，facade 注入时用包装 `InstalledTaskAdapter` | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability)，所有权见 [LAYOUT](LAYOUT.md) |
| trace context | 跨进程帧上可选的 25 字节 trace id、span id 与 flags，Event、Resident 调用与 Task 执行帧带上它，对端 span 与入站请求同属一个 trace | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#trace-context) |
| UploadCredentials、UploadReservation、UploadTokenKey（Livecell 上传票据） | Livecell 上传在 runtime 一侧的凭据与预算：`UploadCredentials` 是一张上传票据（page、连接、CSRF、revision 与字段），`UploadReservation` 是读 body 之前取得、持有到 handler 结束的内存字节预留，`UploadTokenKey` 是签发与校验上传 token 的密钥，N>1 与重启前后必须用同一份 secret，轮换时旧 secret 留作只校验的 key | [LIVECELL 的 Transport 合同](LIVECELL.md#4-transport-合同) |
| WarnWindow | Livecell 的告警限流窗口：超载拒绝按次数出现，逐次 warn 会让日志随攻击流量无界增长，每个窗口只放行一条并附带被合并的次数，逐次计数仍由指标承担 | [LIVECELL 第 9 节](LIVECELL.md#9-安全合同) |
| WireShape、WireSurface（wire 形状指纹） | 宏为 `#[task]`、`#[event]`、`#[dispatch]`、`#[resident]` 声明计算的载荷形状指纹，facade 收集后放进 Fabric Hello 的形状表；`WireSurface` 是指纹所属的声明面（`Task`、`Dispatch`、`Event`、`Resident`），数值进入跨进程交换的表、不能重排。载荷按字段名编码，形状表只做诊断，不参与选路与拒收 | [FABRIC-TRANSPORT 的 wire 形状表](FABRIC-TRANSPORT.md#wire-形状表) |
| work_intake | 本进程是否接纳新的 dispatch 与 Task 执行。停机开始时变为假，对端把它移出选路，Resident 放置不受影响 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| 不握手下界 | `PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`，默认 4.5 秒。takeover window 不短于它时，稳定视图下的接管可以跳过 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 接管跨度 | takeover window 与离开保持期中较大者，默认 7.5 秒。新 owner 冷激活前至少要等满它或完成 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 静默排除 | 连续 15 秒收不到某成员的放置探针、且被 quorum 个成员同时报告时，把它移出 Resident 与显式内存 Cron 的候选集 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| 离开保持期 | 不握手下界加 `lease_duration`，默认 7.5 秒。从确认前任离开起算，等满后前任的租约一定已经失效 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 视图指纹 | 每个进程每个 mesh tick 算出的 membership 投影指纹（`id`、`generation`、`accepting`、task gates、capabilities、`resident_hosting`），经 Fabric session 推送给每个成员。指纹与本机相同且 3 秒内新鲜的成员数（含本机）达到 quorum 时，放置视图才有效 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| wire 键 | 声明的 `name` 经 `kxed_core::key_of` 派生的 64 位键，跨进程帧与 Task 存储用它区分声明；两条声明的键相同时启动失败。宏不接受 `kind` 参数 | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |

## 平行类型

下面的名字在 auth 与 Fly 各有一份：Fly 不依赖 `kxed-core` 与 auth plugin，同一个业务概念只能各写一个类型。两份的变体与字段一一对应，只差载荷里的 principal 类型；同时 glob 导入时按路径写。

| 名字 | auth（`kxed::plugins::auth`） | Fly（`kxed::plugins::livecell::fly::account`） |
| --- | --- | --- |
| `TotpRekey` | `SeaOrmAccounts::rekey_totp` 的结果，字段 `rekeyed` 与 `unreadable`，`auth totp rekey` 输出它 | `AccountAdmin::rekey_totp` 的结果，字段相同，`fly totp rekey` 输出它 |

两套账户表上的方法同样按同一组名字对齐，完整对照见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)。JSON 两步登录的结论只有 auth 的 `LoginStep` 一份（`Authenticated(AuthPrincipal)` 与 `Challenge(String)`），`ctx.accounts()?.login` 与 `ctx.fly_two_factor()?.login` 都返回它；Fly 的 `AccountLogin` 是 `AccountService::login` 交给 Fly 账户页的结论，载荷是 `AccountPrincipal`，auth 没有同名类型。

下面的名字在 Task、notify 与 search 各有一份：三者各自持久化自己的死信与 outbox，载荷不同，id 的类型随存储不同（Task 是 `TaskId`，另两处是 `u64` 行号）。共有字段同名同义，同时 glob 导入时按路径写。

| 名字 | 共有字段 | Task（`kxed::task`） | notify（`kxed::plugins::notify`） | search（`kxed::plugins::search::sync`） |
| --- | --- | --- | --- | --- |
| `DeadLetter` | `id`；`failed_at`（进入死信的时刻，JSON 与命令列写 `failed_at_ms`） | `name` 与最后一次失败的 `failure`（`code`、`message`） | `outbox_id`、`notification_id`、`channel`、`recipient`、`name`、`body`、`reason`、`attempts` | `index`、`key`、`seq`、`reason`、`attempts` |
| `DeadLetterReplay` | `replayed`（已重放的部分）、`next`（下一次调用的 `after`）、`interrupted`（中途的存储错误，此前已重放的部分仍然有效） | `replayed` 是 `(旧 id, 新 TaskId)` 列表，另有记录解不开而没能重放的 `failed`；实现 `Serialize` | `replayed` 是放回 outbox 的条数 | `replayed` 是重新入队的 key 数 |
| `RelayReport` | `claimed`、`retried`、`dead_lettered`、`unavailable` | 没有 relay | `delivered`、`offline`、`unconfirmed`、`released` | `keys`、`applied`、`ignored`、`reissued`、`abandoned`、`written` |

三条 retry 命令的 `--json` 都带重投成功的条数 `retried` 与续接用的 `next`：`task dead retry` 另有逐行的 `items`（`old_id`、`new_id`、`error`），`search dead retry` 另有 `index`。

下面两个类型都描述 Fly 的当前账户，用途不同，不要互相代替。

| 名字 | 所在 | 内容与用途 |
| --- | --- | --- |
| `AccountProfile` | `kxed::plugins::livecell::fly::account`，`AccountService::profile` 返回 | 账户页的记录：用户名、显示名与是否启用 TOTP，经账户 service 读写 |
| `ViewerProfile` | `kxed::plugins::livecell`，`PanelAccess::profile` 返回 | 只读的展示资料：显示名、头像、当前租户里的角色与顶栏要列的成员租户 `menu_tenants`（当前租户与另外至多 `MENU_TENANT_LIMIT` 个，多一个时切换器给出「查看全部」，不是全部成员租户），Panel 在 mount 时取一次交给顶栏条目、缺省账户菜单与 `ctx.viewer_profile()`；`FlyAccounts` 从 `AccountProfile` 与 `tenants_capped` 拼出它 |

下面两个类型都是租户切换器里的一个租户，字段 `id`、`name` 与是否当前租户一一对应，当前租户都由 `with_current(bool)` 写入。

| 名字 | 所在 | 内容与用途 |
| --- | --- | --- |
| `ViewerTenant` | `kxed::plugins::livecell`，`ViewerProfile::menu_tenants` 的元素 | 宿主交给 runtime 的展示资料，字段公开，`ViewerProfile::current_tenant` 按它找当前租户 |
| `TenantChoice` | `kxed::plugins::livecell::sdui`，`TenantSwitcher::make` 的条目 | SDUI 切换器自己的展示副本，组件不要求外部身份类型实现 `Clone`；Fly 顶栏与账户页按值从 `ViewerTenant` 转换 |

下面两个名字都是 handler 里这次请求的身份，交给不同的接收方。

| 名字 | 所在 | 由谁认出 | 交给谁 |
| --- | --- | --- | --- |
| `Identity` | `kxed::identity`，认证 plugin 提供，`ctx.require_identity().await?` 或 `ctx.identity()` 取 | primary guard 上认证出的身份 | kxed 后端：`ctx.authorize`、`CurrentTenant`、`Identity::uid()` 寻址，交给 Task 时转成 `TaskIdentity` |
| `RequestViewer` | `kxed::plugins::livecell`，`LivecellPlugin` 提供，handler 参数 | 与 Livecell 首屏同一规则，按 `auth.guard_paths` 取路径所属 guard 的身份 | 收 `&Viewer` 的 Fly 与 Livecell service，例如 `ResourceError::validate_localized(.., viewer)`；解引用到 `Viewer` |

下面两个名字只差语序，方向相反：`AppCtxLivecell` 是 kxed 上下文取 Livecell 的 ctx 扩展 trait（`ctx.livecell()?`），`LivecellAppCtx` 是 Livecell 页面与 Resource service 取 `AppCtx` 的槽位（`LivecellPlugin::app_ctx()` 发放）。条目是「LivecellAppCtx、AppCtxLivecell」。

## 多义词

`actor`、`command`、`Denied` 与 `Forbidden`、`event`、`generation`、`guard`、`kind`、`key`、`notify`、`Notification`、`policy`、`publish`、`routes`、`scheme`、`session`、`Table` 与 `Record`、`tenant`、`webhook`、`widget` 与「删除账户」各有几个互不相关的含义，或同一含义在不同层有两种叫法。下面每个词一小节，每个含义一条，写明它出现在哪里；遇到时先按出处认出是哪一个，再查上面表里的对应条目。

### actor

两者都指「这次操作是谁做的」，类型不同。

- 审计操作者：`kxed_core::audit::Actor`，由 guard 加 subject 组成，`TaskCtx::actor()`、审计列与 `audit.actor_id_type` 指它。条目是「audit、#[audit]、Actor（审计列与软删除）」。
- Fly 代登录者：`FlyAccounts::admin_for(actor)` 的 `actor` 是 `FlyActor`，handler 里由 `FlyAccounts::actor_of(&viewer).await?` 从可信 viewer 取得，abilities 不含 `*` 的 token 取不到，没有 `From<i64>`；id 来自服务端数据的运维命令、Seeder 与测试用 `FlyActor::trusted(id)`，它不经 `actor_of` 的校验；`ManagerGuard::with_actor(actor, roles)` 同样收 `FlyActor`，`ManagerGuard::actor()` 返回这个 `FlyActor`，调用者在租户里的角色字段叫 `actor_role`；`kxed::livecell::admin` 日志的 `actor` 字段是它的 `i64` 账户 id（`actor.id()`）。手里只有 `audit::Actor` 时先核对它的 guard 是账户所属 guard，再用 `kxed_livecell_fly::account::account_id(subject)` 取账户 id。条目是「AccountAdmin、AccountAdminRef、FlyAdmin（管理面）」。

### command

后端文档里的「命令」是第一种，LIVECELL 与 SDUI 文档里的「命令」是第二种。

- 运维命令：编译出的应用 binary 自带的子命令（`./app task list`），用 `#[derive(Command)]` 与 `#[command(..)]` 声明，命令模型在 `crates/core/src/command/`；错误码前缀 `command_`、「命令进程」与 SPEC 的命令退出码都指它。条目是「Command、#[command]」。
- Livecell 命令：浏览器 runtime 经 WebSocket 或 HTTP 发给组件的一次事件请求，LIVECELL 写作「客户端命令」「HTTP 命令」，期限是 `command_timeout`，回执里的 `error.code` 是浏览器 wire 合同。条目在 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)。

### Denied 与 Forbidden

两者是同一个结论「当前 viewer 无权」，按层叫法不同。Fly 是业务层，按「规则判定不放行」叫 `Denied`；runtime 与 SDUI 贴着 HTTP 403 叫 `Forbidden`。

- Fly：`ResourceErrorKind::Denied` 与 `ResourceError::denied(..)`。条目是「ResourceError、RecordError」。
- runtime 与 SDUI：`LiveError::forbidden(..)`（kind `Forbidden`，wire code `component_forbidden`），内容区结论 `ViewState::Forbidden` 与结果页 `ResultView::forbidden()`，表格取数失败 `RecordError::forbidden(..)`（`is_forbidden()`、`Table::forbidden_heading`、`data-state="forbidden"`），列表 `ListState::forbid(..)`（`data-list-state="forbidden"`）。条目是 `LiveError`、「ViewState、StatusView、ResultView」与「ResourceError、RecordError」。
- 转换点：`From<ResourceError> for LiveError` 与 `From<ResourceError> for RecordError` 把 `Denied` 转成 `Forbidden`，`From<LiveError> for ResourceError` 与 `From<RecordError> for ResourceError` 反向转回，Fly 的结果页用 `ViewState::Forbidden` 呈现 `Denied`。
- Fly 账户：`AccountError::Denied` 只表示当前登录状态不能执行这个账户操作（例如会话不属于账户 guard），账户页与 `FlyAdmin` 是 403，经 `?` 进 Resource 页是 `ResourceErrorKind::Denied`。登录中的会话已不成立（账户被删除或停用、安全戳已更换、认证记录被撤销）是 `AccountError::SignedOut`（401），两步验证挑战不再成立（过期、没有挑战、签发后账户被删除、停用或换了安全戳；service 的 `challenge` 为此返回的 `Denied` 也在挑战页呈现为它）是 `AccountError::ChallengeInvalid`（401，转成 `AppErr` 时 code `invalid_login_challenge`），都不是 `Denied`。账户不存在是 `AccountError::NotFound`，不是租户成员是 `AccountError::NotMember`，两者都是 404、在 Resource 页是 `NotFound`；表单的 CSRF 令牌失效是 `AccountError::CsrfRejected`（403）；已停用的账户登录与错误密码同为 `InvalidCredentials`。逐个变体的状态码见 [Fly 的 AccountError 的出口](FLY.md#accounterror-的出口)。

### event

三个互不相关的含义，按出处区分。

- 业务 Event：`#[event]` 结构体与 `ctx.emit(event)` 发布、`#[on(E)]` 订阅的消息，名字同时是跨进程声明名和 WebSocket 信封里的 `kind`。条目是「Event、#[event]、ctx.emit、#[on]」与「kind（Event）」。
- Livecell 组件的 `event`：`LiveComponent::event(&mut self, event: ComponentEvent, ctx)`，浏览器回传的一次点击或输入在服务端的处理入口，与 `mount`、只读 `query` 一起可以异步取数，`render` 不行。见 [LIVECELL 的组件生命周期](LIVECELL.md)。
- `ErrorEvent`：`App::report_errors(reporter)` 交给 `ErrorReporter` 的一条错误上报记录。条目是「ErrorReporter、ErrorEvent」。

### generation 与代次

配置键里是第三种，Cron 存储协议里是第二种，Fabric 与 membership 里是第一种。

- 进程身份的 generation：同一 `NodeId` 每次启动取得的编号，属于 Fabric。重启后变化，旧编号的帧与结算不再生效。业务开发不接触，条目在「框架内部机制」的 `generation`。
- Cron 计划的 incarnation：一份计划取消后按同样内容重建，id 不变而取得的新编号。旧编号的取消与宣告只作用于自己。条目在「框架内部机制」的 `incarnation`。
- `App::cron` 声明的代次：一次构建里全部 `App::cron` 声明共用的编号，缺省是构建时刻。三种里只有它能配置，键是 `tasks.cron.generation`，条目在「部署与运维」的同名一行。

### guard

认证 guard 是一套用户体系；`ManagerGuard` 是 Fly 改成员角色时保住管理员的守卫，两者无关。

- 认证 guard：`AuthGuard::new(name)` 声明的用户体系，名字类型 `GuardName`。`FlyAccounts::with_guard(name)?` 选 Fly 账户属于哪一个，start 时经 `AccountService::set_guard` 交给账户 service，shutdown 经 `clear_guard` 撤回，自写 service 用 `GuardBinding` 保存这份绑定；`Viewer::with_guard` 只给宿主构造的 viewer 记标签。条目是 guard、GuardNameError 与「GuardBinding、set_guard、clear_guard（账户 service 的 guard 绑定）」。
- 成员守卫：`ManagerGuard` 与 `FlyAccounts::manager_guard()`，`FlyAdmin::with_manager_guard(..)` 换一份，`AccountAdmin::update_member` 与 `remove_member` 的参数 `manager_guard` 收它。条目是「ManagerGuard、manager_guard（保住管理员）」。

### kind

业务代码只会碰到前两种，后两种不由业务填写。

- Event 的 `kind`：WebSocket JSON 信封里的字段，取 Event 的 `name`，前端按它区分消息。条目是「kind（Event）」。
- `LiveError` 的 kind：Livecell 组件错误的分类，决定 wire code、HTTP 状态码与日志级别。条目是 `LiveError`。
- Fabric 的 wire kind：帧头里区分消息种类的编号，`0..=32` 是框架保留段，全部 `#[dispatch]` 共用 33。条目是「kind（wire 与 Task 存储）」。
- Task 存储的 `kind` 列：存的是声明的 wire 键，不是上一条的编号。条目同上。

### key

前四种由调用方给出，投递键由框架按幂等键或 TaskId 给出，wire 键由声明的 `name` 派生。前三种都用来防重复，挡住的东西不同，对照表见 [后台任务的去重与并发限制](guide/04-tasks.md#去重与并发限制)。

- 幂等键：提交 Task 或发布 Event 时写的 `.key(k)`，同键重提拿回同一个 Task，只认客户端重发的同一请求。条目是 `idempotency key`。
- 唯一键：`#[task(unique = "..")]` 或 `.unique(k)`，同键那一条结束（或开始执行）前再提交拿回它，不重复入队。条目是「unique（唯一键）」。
- 互斥键：`#[task(exclusive = "..")]` 或 `.exclusive(k)`、`.exclusive_or_skip(k)`、`.exclusive_or_queue(k)`，同键同一时刻只执行一条，不挡提交。条目是「exclusive（互斥键）」。
- 子任务键与亲和 key：`MapCtx` 提交 child 时的 `ChildKey` 与提交时的亲和 key，都是调用方的字符串，越界时各有自己的错误。条目是「key（Task）」。
- 投递键：`TaskCtx::delivery_key()`，同一条 Task 记录每次 attempt 都相同，handler 用它对外部副作用去重。条目是「投递键（delivery key）」。
- wire 键：`TaskSpec::KEY` 这类 64 位键，跨进程帧与 Task 存储用它区分声明，宏不接受手写。条目是「wire 键」。

### notify

四个含义按调用的对象区分：Resident 句柄、上下文本身、`ctx.livecell()?` 的句柄与 Livecell 组件事件的 `EventCtx`。

- Resident 的 `notify`：`ctx.resident::<R>(id).notify(message)`，给一个 Resident 单向投递消息、不等 reply，至多一次，`Ok` 只表示已交给 owner，handler 是否执行成功调用方不知道。见 [Resident 教程](guide/06-residents.md)。
- 通知 plugin 的 `notify`：`ctx.notify(&to, notification)`，给一个收件人发一条持久通知，落库后经站内信或在线推送送达。条目是「notify（通知 plugin）」。
- Livecell 的会话通知：`ctx.livecell()?.notify(uid, (level, message))`，在事件之外给一个登录用户的全部 Livecell 会话弹一条页面右上角的即时提示，不落库，不在线时收不到。条目是「Livecell、runtime_error_of」。
- Livecell 事件里的 `notify`：组件 `event` 里的 `ctx.notify(level, message)`，随本次响应把提示投到当前会话的在线 page；SDUI 的 `Notification::send(ctx)` 走它。见 [LIVECELL 第 10 节](LIVECELL.md#10-通知和-realtime)。

### Notification

两个类型分属不同 crate，同时 glob 导入时按路径区分。

- `kxed::plugins::notify::Notification`：通知 plugin 的 trait，一种业务通知实现它，声明通道与正文。条目是「notify（通知 plugin）」。
- SDUI 的 `Notification`：Livecell 页面右上角的轻提示 builder，`Notification::success(..)` 在 event 里 `send` 给当前页面，不落库。见 [SDUI 的反馈](SDUI.md#反馈)。

### policy

前者按 URL 裁决，后者按业务对象裁决，两者可以同时使用。

- authz 的 policy：`authorization.policies` 里按路径、HTTP method 与角色写的规则，`AuthorizationPlugin` 在 handler 之前统一裁决，默认拒绝。见 [authz README](../plugins/authz/README.md)。
- 对象级 `Policy<R>`：应用为资源类型写的 trait 实现，handler 取出对象后 `ctx.authorize(..)` 调用它。条目是「Policy（对象级授权）」，入口对照见 [AUTH 的授权入口对照](AUTH.md#授权入口对照)。

### publish

前者发生在装配期、只在 plugin 之间传值，后者发生在运行时、把消息送到 Livecell 页面。

- plugin 声明期的 `publish`：`PluginDeclaration::publish(value)`，plugin 在 `declare` 里发布一个只凭构造参数就确定的值，其他 plugin 的 `check_config` 与 `start` 经 `ProcessLocalProbe::published::<T>()` 读到，`config check` 预检因此也能核对；例如自己挂载登录页的 plugin 发布 `LoginPageRegistration`。见 [PLUGIN 第 7 节](PLUGIN.md#7-声明依赖)。
- Livecell 的 topic `publish`：`ctx.livecell()?.publish(topic, name, payload)`，给订阅这个 topic 的每个 page 发一条消息，page 在自己的页锁内执行 `LiveComponent::info` 再重渲染，不落库、不补发；`#[on]` 订阅把业务 Event 变成页面刷新时用它。见 [LIVECELL 第 10 节](LIVECELL.md#10-通知和-realtime)。

### routes

三者名字相同，按写法区分：方法调用、`./app` 之后的命令与带 `!` 的宏。

- `App::routes(|router| ..)`：注册业务 HTTP 路由的入口，闭包拿到 `Router`。见 [HTTP 路由教程](guide/02-http.md)。
- `./app routes`：应用 binary 自带的离线命令，列出应用注册的 HTTP 方法与路径。见 [内建命令](guide/09-commands.md#内建命令)。
- `routes!(..)`：`openapi` feature 的宏，收集同一路径上带 `#[utoipa::path]` 的 handler，交给 `router.api(..)` 同时挂路由与进文档。条目是「OpenApiPlugin、Router::api」。

### scheme

两者都出现在认证教程里，按出处区分：前者描述身份是怎么认出来的，后者描述对方怎么签 webhook。

- `Identity` 的 scheme：`Identity::scheme()`，认证 plugin 构造身份时写下的认证方式名，经 `for_task()` 随 `TaskIdentity` 序列化进 Task 的 payload。条目是「Identity（认证身份）」，见 [AUTH 的身份合同](AUTH.md#身份合同)。
- webhook 的 scheme：来源类型的 `WebhookSource::SCHEME`，取 `WebhookScheme` 的 `Stripe`、`Github`、`StandardWebhooks` 或缺省 `Kxed`，决定签名头与 MAC 输入的格式；只在代码里声明，配置只给密钥，`App::webhook::<S>()` 让预检按它检查密钥。条目是「VerifiedWebhook、WebhookSource、WebhookScheme」。

### session

四个含义，按出处区分，类型名不同，文档里单写 session 时必须带限定。

- Fabric session：一对活进程之间的一条多路 TCP 连接，承载 tell、ask、Reply 与控制帧。条目是「session（Fabric）」。
- cookie session：`SessionPlugin` 的 HTTP 会话，存在 `session.backend` 选定的 store 里。条目是「Session、SessionPlugin（cookie session）」。
- 认证会话：auth 的 `AuthSessions` 管理的可撤销登录记录（`StoredAuthSession`），绑定 guard 与身份。条目是「AuthSessions、PasswordVerifier」，见 [AUTH](AUTH.md)。
- Livecell 页面会话：一个浏览器页面与服务端之间的 Livecell 连接及其组件状态，持有进程内存，`notify_viewer` 返回的会话数计的就是它。条目是「page root、page region」。

### Table 与 Record

两组同名类型分属不同 crate，一个模块里同时 glob 导入时按路径写。

- 命令输出：`kxed::command::Table` 是运维命令的分页表格结果，列名是 snake_case；`kxed::command::Record` 是按添加顺序输出的键值结果。两者不进 prelude，免得与 `sea_orm_migration::prelude::*` 的 `Table` 撞名。见 [运维命令教程的写一条命令](guide/09-commands.md#写一条命令)。
- SDUI 表格：`kxed_livecell_sdui::Table` 是 Livecell 页面上的表格组件，`kxed_livecell_sdui::Record` 是表格的一行，带稳定 key 与整条记录的 JSON。见 [SDUI 的表格](SDUI.md#表格)。

### tenant

前两种是租户从哪里来，后两种是数据库里的作用域：第三种属于 kxed 后端，第四种属于 Fly。

路径 `kxed::tenant` 与 `kxed::audit` 随 `seaorm-*` feature 多出条目，已有条目不变：未开时它们只是模块，`kxed::tenant` 含 `CurrentTenant`、`tenant_route`、`TenantId` 等；开启后同一路径同时是属性宏（`#[kxed::tenant]`、`#[kxed::audit]`）与 SeaORM plugin 的超集模块，原有条目指向同一个定义，另加 `TenantScoped`、`*_in` 写入函数与 `soft_delete` 这类实体函数。未开 feature 时这些附加条目不存在，不会解析到别的定义。

- 身份的租户：`Identity::tenant()`，认证方写进身份，JWT 由 `auth.jwt.tenant_claim` 指定从哪个 claim 取。条目是「Identity（认证身份）」。
- `CurrentTenant` 与 `tenant_route`：从身份取出租户并核对路径参数。条目是「CurrentTenant、tenant_route」。
- `#[tenant]`：SeaORM 实体上的租户列声明，列名缺省 `tenant_id`，此后 `Entity::find(&ctx)?`、`model.insert(&ctx, &db)` 这类读写都先传租户，自动加当前租户的条件，不带租户的 `Entity::find()` 编译失败。这些方法来自 `#[tenant]` 为实体实现的 trait `TenantScoped`，prelude 匿名引入它。它是查询构造时加的条件，不是数据库的行级安全。见 [SeaORM plugin 的多租户作用域](../plugins/seaorm/README.md#多租户作用域)。
- Fly 的 `DataScope`：Fly SeaORM 数据服务的 `scope_resolver(Viewer)` 返回的归属条件，`DataScope::tenant(column, value)` 加进 Resource 的查询、总数、更新与删除，并固定新建记录的归属值。Fly 不依赖 `kxed-core`，所以不用 `#[tenant]`，两套写法并存。条目是 `DataScope`，见 [FLY 的可选 SeaORM 数据服务](FLY.md#可选-seaorm-数据服务)。

### webhook

三者都以来源类型 `S: WebhookSource` 为参数，按写在哪里区分：组装 App 时、handler 里调用时、handler 参数里。

- `App::webhook::<S>()`：把来源登记进预检，`config check` 与启动按 `S::SCHEME` 检查 `webhooks.<name>` 的密钥。登记不是使用的前提，漏写时下面两种照常工作，只是缺密钥要到请求时才 500，首次用到时写一条 warn。见 [签名与 webhook 教程的接收 webhook](guide/18-signing-webhooks.md#接收-webhook)。
- `ctx.webhook::<S>()?`：取来源的 `Webhook` 句柄，`sign(body)` 为出站请求生成签名头，`verify(headers, body)` 手动验签。
- `VerifiedWebhook<S>`：handler 参数位置的 extractor，按原始 body 验签，验过才进 handler，失败 403 `signature_invalid`。条目是「VerifiedWebhook、WebhookSource、WebhookScheme」。

### widget

四处都指仪表盘上的一块卡片，按所在 crate 与写法区分：SDUI 的只负责渲染，Fly 的还负责取数。

- SDUI 的 trait `Widget`：一块卡片的渲染合同，交出外壳并按 `ClosureCtx` 渲染正文，不取数；SDUI 的 `Dashboard` 与卡片容器用 `.widget(w)` 收它。见 [SDUI 的只读详情与仪表盘](SDUI.md#只读详情与仪表盘)。
- Fly 的 trait `DashboardWidget`：Fly 仪表盘页的一块卡片，按可信 viewer 异步取出读数，再同步组装成一个 SDUI `Widget`。条目是「Panel::dashboard、DashboardContract、DashboardWidget」。
- 关联类型 `DashboardWidget::Widget`：上一条组装出的 SDUI widget 的具体类型，例如统计卡片的类型。
- `DashboardWidgets::widget(w)`：`DashboardContract::widgets` 返回的卡片清单上加一块 Fly 卡片的 builder 方法，收的是 `DashboardWidget`，不是 SDUI `Widget`。见 [FLY 的仪表盘](FLY.md#仪表盘)。

### 删除账户

两套账户表的删除入口同名，结局不同，按账户表区分；外键引用时两边都是 409 `account_referenced`，完整对照见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)。

- `with_accounts()` 账户表的 `SeaOrmAccounts::delete_current(&identity)`、按 id 的 `delete_user(id)` 与事务内的 `delete_current_within(&txn, &identity)`、`delete_user_within(&txn, id)`：账户不存在返回 `Ok(false)`，`delete_current` 与 `delete_user` 在方法内撤销这个账户的认证记录，两个事务内的入口随应用事务提交、不撤销。运维命令是 `auth user delete`。条目是「SeaOrmAccounts、with_accounts（账户表）」。
- Fly 的 `AccountAdmin::delete_user(user)` 与 `SeaOrmAccountService::delete_user_within(&txn, user)`：账户不存在返回 `NotFound`，方法只删账户、成员关系与两步验证，认证记录在下一次校验时失效；`delete_user_within` 的事务开在别的库上时返回 `WrongDatabase`（500 `account_transaction_database_mismatch`），与 auth 的同名方法同一比法；handler 里经 `FlyAdmin::delete_user_within` 调用，错误已是 `AppErr`。运维命令 `fly user delete` 在提交后另外撤销认证记录。见 [Fly 的参考实现](FLY.md#参考实现-seaormaccountservice)。

### push、broadcast 与 notify

这六种写法都能把消息送到用户的连接上，按「送给谁」与「离线时要不要保留」选；前三种面向 WebSocket 连接与站内信，后三种是 `ctx.livecell()?` 句柄面向 Livecell 页面的方法。

| 写法 | 送给谁 | 离线时 | 用于 |
| --- | --- | --- | --- |
| `ctx.push(uid, event)` | 绑定到这个 uid 的全部连接 | 返回 `Ok(false)`，消息不保留 | 即时的定向提示，例如「你的导出好了」 |
| `ctx.broadcast(topic, event)` | 加入这个 topic 的全部连接，尽力投递、不保证顺序 | 不保留 | 房间、看板这类群发 |
| `ctx.notify(&to, notification)` | 一个收件人，按 `Notification::via` 走站内信、在线推送或两者 | 站内信落库保留，在线推送经 outbox 重试 | 用户回来后还要能看到的通知，例如订单状态变化 |
| `ctx.livecell()?.notify(uid, (level, message))` | 这个登录用户此刻打开的全部 Livecell 页面 | 不保留 | Livecell 或 Fly 页面上的即时提示，例如后台导出完成 |
| `ctx.livecell()?.broadcast(topic, effect)` | 订阅这个 topic 的全部 Livecell 页面 | 不保留 | 页面上的群发更新，与上面的 `ctx.broadcast` 同样按 topic 寻址 |
| `ctx.livecell()?.broadcast_all(effect)` | 本集群此刻打开的全部 Livecell 页面，不按 topic 也不按用户筛选 | 不保留 | 全站公告这类面向所有页面的提示 |

按用户寻址的写法都收登录用户的 `Uid`（`identity.uid()` 或 `Uid::of(&guard, subject)`），同一个值直接交给 `ctx.push`、`ctx.notify` 与 `ctx.livecell()?.notify`；`Recipient::user_of(&guard, subject)` 与 `Uid::of` 参数顺序相同，得到同一个收件人。组件与 plugin 直接取 `LivecellRuntime` 时，同名的 `broadcast` 与 `broadcast_all` 寻址与句柄相同，错误是 `RuntimeError`。

push 与 broadcast 的合同见 [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast)，notify 见 [通知教程](guide/17-notifications.md)，Livecell 句柄的投递见 [LIVECELL 的在 handler 与 Task 里投递](LIVECELL.md#在-handler-与-task-里投递)。
