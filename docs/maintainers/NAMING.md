# 命名规范

先查所属模块已有的名字。一个概念用一个名称，配置、错误码、指标和命令沿用同一领域词。例外写入[例外表](#11-例外表)。

[包与目录](#1-cratepackage二进制与目录) · [类型](#2-公开类型与-trait) · [方法](#3-方法与函数) · [配置](#5-配置键环境变量与-feature) · [错误码](#6-错误码) · [指标](#7-指标告警日志与-span) · [自动检查](#12-机械检查的出处)

## 1. crate、package、二进制与目录

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 包名由目录推导：`crates/<d>` 为 `kxed-<d>`（顶层主包为 `kxed`），`third_party/<d>` 为 `kxed-<d>`，示例为 `kxed-example-<d>`，夹具为 `kxed-<d>` | `kxed-plugins`、`kxed-macros`、`kxed-livecell` | `orders-consumer` | 从目录直接写出 `-p` 参数并识别层级 |
| 二进制名等于包名，示例不改名 `[[bin]]`；多二进制包（benchmark）写 `kxed-<领域>-<角色>`，源码放 `src/bin/<去前缀 snake_case>/main.rs`；fuzz 放 `fuzz/fuzz_targets/<名>.rs` | `kxed-resident-orchestrator` -> `src/bin/resident_orchestrator/main.rs` | `[[bin]] name = "kxed-orders"` | 避免示例抢占核心与插件命名空间 |
| feature 用 kebab-case：facade 写 `<短名>-<内层名>`（内层 `storage-<db>` 在 facade 省去 `storage-`），包内存储后端统一写 `storage-<db>`，TLS 写 `tls`、`tls-ring` | facade `task-postgres` 对应 `kxed-runtime/storage-postgres` | `orders_export`、包内 `seaorm-postgres` | 由 facade 特性名直推内层特性 |
| 模块名取主类型 snake_case 且不省下划线；组件集合用复数，单概念用单数；禁叫 `errors`、`utils`、`util`、`helpers`、`misc`、`common` | `fields/code_editor/`、`widgets`、`mod error` | `fields/dateinput/`、`mod utils` | 按类型名即可定位源文件 |
| 上下文扩展 trait 统一放在所属包 `src/ctx.rs`；多条运维命令集合叫 `commands`，单条或模型叫 `command` | `crates/plugins/src/cache/ctx.rs`、`src/commands.rs` | `src/app_ext.rs` | 查找 `ctx` 方法与命令入口路径固定 |
| `xtask` 子命令用 kebab-case，以实现模块名开头，入口函数统一叫 `run` | `code-shape` -> `code_shape::run` | `orders-smoke` -> `smoke_orders::run_cli` | 从 CLI 命令直达实现模块 |

## 2. 公开类型与 trait

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 同一插件或能力共享域词 `D`：`DPlugin`、`DConfig`、`DCapability`、`DError`、`DMetrics`、`AppCtxD` | `CachePlugin`、`CacheConfig`、`CacheError`、`AppCtxCache` | `OrdersPlugin` 配 `PurchaseConfig` | 按插件名推知全套关联类型 |
| 配置段以 `Config` 结尾；运行期无反序列化参数用 `Settings`；按次传入选项包用 `Options`，禁写 `Opts`、`Params` | `SearchConfig`、`SyncSettings`、`LoginOptions` | `ExportSection`、`OrderOpts` | `ConfigSection` 默认剥离 `Config` 后缀 |
| 公开错误类型以 `Error` 结尾（例外见第 11 节）；禁止缩写 `Fut`、`Reg`、`Decl`、`Stats` | `HttpClientError`、`TaskRegistration`、`ResidentMetricsSnapshot` | `PaymentErr`、`OrderFut`、`CartStats` | 完整单词在报错中可读易搜 |
| 执行上下文以 `Ctx` 结尾且参数名叫 `ctx`（已有无参 `render` 时带上下文版叫 `render_with_context`）；纯数据载体仅 `RequestContext` 与 `TraceContext` 用 `Context` | `AppCtx`、`TaskCtx`、`MountCtx` | `ExportContext` 作钩子参数 | 与核心 `AppCtx` 保持一致 |
| 存储 trait 叫 `<Domain>Store`，实现叫 `<Backend><Domain>Store`（`Memory`、`Sql`、`Redis`，不用库名），擦除包装叫 `Shared<Trait>` | `AuthStore`、`MemoryAuthStore`、`SharedAuthStore` | `QuickCacheStore` | 对齐配置值，换底层库不改公开名 |
| 后端与分类枚举带域前缀：`<Domain>BackendKind`、`SearchEngineKind`、`<Domain>Kind`；冲突准入用 `<对象>Policy`，展示与运行开关用 `<对象>Mode` | `CacheBackendKind`、`UniquePolicy`、`ThemeMode` | 裸 `Kind`、裸 `Mode`、`ToggleMode` | 平铺导出后仍能分辨归属域 |
| `<X>Source` 仅用于数据提供方 trait 及 `Shared<X>Source`；表示来历的枚举一律用 `<X>Origin` | `TenantSource`、`TaskOrigin`、`ErrorOrigin` | 来历枚举 `InvoiceSource` | 区分数据源接口与来源分类 |
| 异步任务引用叫 `Handle`，可寻址实体引用叫 `Ref`；禁止无作用域语义的公开类型别名 | `TaskHandle`、`ResidentRef` | `SessionHandle`、`OrderPool = DatabaseConnection` | 沿用 Tokio 与 Actor 通行区分 |
| 禁止同名不同义的公开类型（跨面例外须登记在 [GLOSSARY](../reference/GLOSSARY.md#平行类型)）；SDUI 表单以 `Form` 结尾；内置管理页以 `Resource` 结尾，业务资源用复数名词 | `LoginForm`、内置 `UsersResource`、业务 `Orders` | 业务 `OrdersResource`、内置裸 `Members` | 全局搜索唯一，内置名不抢业务词 |

两步验证通用 API 与错误码统一使用 `two_factor`（中文写「两步验证」），专指验证器算法或密钥时使用 `totp`（中文写 TOTP 或「验证器」）。

## 3. 方法与函数

### 3.1 映射、查找、谓词与上下文后缀

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| `_of` 仅表示派生属性、错误映射或按名选取具名实例，禁用于按主键操作记录；转入 `AppErr` 写 `<来源>_error_of`，转出写自由函数 `into_<目标>_error`，禁写 `_error_from` 或 `_for` 选实例 | `ctx.db_of("reporting")`、`ctx.identity_of("admin")`、`redis_error_of`、`into_live_error` | `orders.cancel_of(42)`、`ctx.cache_for("sessions")`、`live_error_from` | 看到 `_of` 即知是派生、映射或具名选择 |
| 寻址构造区分用户与实体：用户写 `Uid::of(guard, subject)` 与 `Recipient::user_of(guard, subject)`，业务实体写 `Recipient::entity(kind, id)` | `Recipient::user_of(&guard, "42")`、`Recipient::entity("team", "7")` | 实体写 `Target::of(kind, id)` | 防双字符串参数混淆用户与实体 |
| `require_X` 专用于不满足条件时返回 HTTP 错误的取值、断言与守卫层。获取管理句柄不加 `require_` | `ctx.require_state()?`、`admin.require_user_id(username).await?`、`accounts.admin()?` | `accounts.require_console()` | 明确传达「不满足即拒绝请求」 |
| 单条查询写 `find_by_<key>` 或 `get_by_<key>`，集合写 `<复数>_by_<key>`；`lookup` 专用于 ID 转句柄；禁用 CLI 动词 `show` | `accounts.find_by_username(u)`、`tasks.cron_schedules_by_name(..)` | `show_order_by_id(id)` | 对齐 SeaORM 查询习惯 |
| 操作者统一叫 `actor`（角色 `actor_role`），`operator` 专指应用定义的运维角色。auth 与 Fly 同类账户操作同名（当前账户带 `current`） | `accounts.admin_for(actor)`、`set_disabled`、`delete_user_within`、`delete_current_within` | 混用 `caller` 与 `operator`、`remove_account` | 区分审计操作者和业务角色 |
| 返回 `bool` 或 `Result<bool>` 以 `is_`、`has_`、`can_`、`should_`、`may_` 或第三人称动词（`accepts`、`allows`、`matches` 等）开头；`validate*` 只返回 `Result<()>` | `is_clustered()`、`uploads.accepts(token, viewer)` | `draining()`、`verify(token) -> bool` | 区分纯布尔判定与错误校验 |
| 转换前缀用 `as_`（借用）、`to_`（计算/复制）、`into_`（消耗 `self`）；共享调用方事务或作用域写 `within`；在给定上下文求值写 `_in`（首参禁为连接或事务）；上限截断写 `_capped` | `submit.within(&txn)`、`within_actor(actor, fut)`、`Validator::run_in(ctx)`、`payload_bytes_capped` | `save_in(&txn, model)`、`body_bytes_within` | 区分共享事务与上下文求值 |
| 回跳参数统一叫 `return_to`；副作用动词按对象区分：`delete`（持久行）、`remove`（集合/成员）、`clear`（清空）、`reset`（重置）、`revoke`（凭据）、`invalidate`（缓存）、`add_error`（字段报错） | `TopbarCtx::return_to()`、`cache.invalidate(key)`、`event.add_error(..)` | `redirect_to`、用 `invalidate` 报字段错 | 同名动词在全栈表达唯一动作 |

多语言文案方法统一接收 `&impl PageLanguage`（已有英文同名方法时，本地化变体写 `<动词>_localized` 或 `localized_<名词>`，构造器写 `new_localized`，禁写裸 `localized`）；`catalog` 仅作 getter，注入写 `with_catalog`，构建器写 `catalog_builder()`：

| 文案层级 | 方法名 | 查找规则 |
| --- | --- | --- |
| 底层目录层 | `I18n::t`、`Catalog::message` | 按显式传入的 `Locale` 查目录 |
| 应用文案层 | `ctx.t`、`ClosureCtx::t`、`Text::resolve(page)`、`RequestLanguage::t` | 沿应用目录回退链查找，缺失回退 key 原文 |
| 组件内置层 | `Builtin::text(page, key)`、`BuiltinMessage::text(page)`、`Builtin::label(key)` | 优先查应用目录同语言覆盖项，未覆盖则读内置目录 |

### 3.2 限时、闭包、构造器与组件 Builder

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 带 `Duration` 时限写 `x_for(..)`，带 `Instant` 截止时刻写 `x_by(deadline)`，禁写 `_with_timeout` | `TaskService::drain_for(timeout)`、`shutdown_by(deadline)` | `drain_with_timeout(d)`、`drain_for(instant)` | 杜绝时长与绝对时刻混传 |
| `_with` 表示多收插值参数、闭包构造或组件回调；`_using` 仅用于无同名裸方法、显示值全由闭包计算的 SDUI 声明；消耗 `self` 的 setter 禁写 `wrap_`、`append_`；错误附详情写 `_detailed` | `t_with(key, args)`、`options_with(\|ctx\| ..)`、`Transfer::contains_with(check)`、`format_state_using`、`unavailable_detailed` | 已有 `x` 又写 `x_using`、`format_state_with` | 区分静态入口闭包变体与纯计算转换 |
| 免校验直信输入的公开构造器必须以 `_unchecked` 结尾；可失败构造器返回 `Result` 写 `new` 或 `with_x`，`try_x` 仅在已有无错同名 `x` 或非阻塞尝试时使用 | `FlyActor::trusted_unchecked(id)`、`RateQuota::per` 与 `try_per` | 免校验叫 `trusted(id)`、孤立 `try_new` | 安全审计按 `_unchecked` 一次搜全 |
| Builder 分工：fluent DSL（`App`、`ConfigLoader`、SDUI/Fly 组件与子项、`Submit`）用裸名；`*Plugin`、`*Options`、`*Service`、`*Store`、`*Guard` 与分页查询统一写 `with_x`；运行期内部可变安装器写 `set_x` | `TextInput::make("t").label(..)`、`TcpService::with_codec(f)`、`TableQuery::with_page(2)`、`set_upload_handler` | 同一类型并存 `prefix` 与 `with_prefix` | 区分声明式 DSL、配置构建与运行期修改 |
| SDUI 与 Fly 渲染组件构造器叫 `make`，纯数据值、选项与状态类型叫 `new`；时长一律收 `Duration`；`store::rendered` 状态登记用形容词（`locked`），`lock` 专指互斥锁 | `Dashboard::make`、`SelectOption::new`、`debounce(Duration::from_millis(300))`、`register_locked` | 渲染组件叫 `new`、毫秒裸整数、用 `lock` 标只读态 | 构造器、时间单位与锁语义零歧义 |

### 组件开关

SDUI 与 Fly 组件接收 `IntoClosure<bool>` 的条件开关固定两种正负形状：开启默认关闭项写 `x()` 加 `x_if(..)`，关闭默认开启项写 `without_x()` 加 `without_x_if(..)`（严禁 `show_`、`hide_` 前缀，默认开启项不收裸 `bool`）：

- **增加默认隐藏部件**：写 `with_<名词>()`，如 `Pagination::with_edges`、`Pagination::with_total_count`、`Table::with_density_select`。
- **开启交互能力**：用 `-able` 形容词裸名，如 `copyable`、`clearable`、`revealable`、`searchable`、`hoverable`。
- **切换外观形态**：用形容词或模式裸名，如 `Pagination::simple()`、`Tabs::card()`、`TextColumn::badge()`、`FileUpload::avatar()`。

由闭包算出的状态值（`visible`、`authorize`、`checked`、`loading`、`has_more`、`stale`、`expanded`、`open`、`spinning`、`saved`）直接收闭包；有收闭包的 `visible` 的组件同时提供写同一字段的 `hidden()` 加 `hidden_if(..)`。纯数据值替换字段写 `with_<字段>(bool)`（如 `RecordPage::with_more`），底层 HTML 元素属性构建器保持原生布尔属性名。

## 4. ctx 访问器与扩展 trait

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 扩展 trait 命名为 `AppCtx<PascalCase>`，置于所属包 `src/ctx.rs`，对 `C: AsRef<AppCtx> + ?Sized` 实现 blanket impl | `AppCtxCache::cache` | `AppCtxOrderStore::order_stores` | HTTP、WS、Task、Resident 全上下文无缝共享 |
| 服务句柄访问器用去后缀名词（省去 `get_`、`Service`、`Runtime`），未注册回 500 `state_not_registered`；业务经访问器取官方插件句柄，`require_state` 留给业务自有状态 | `ctx.tasks()?`、`ctx.http()?`、`ctx.redis()?` | handler 写 `ctx.require_state::<SearchClient>()?` | 统一调用入口，直观体现目标服务 |
| 动作方法用动词；上下文布尔判定以 `is_` 开头，本进程限定词置于末尾写 `_local`（禁写 `_locally`） | `ctx.submit(t).key(k).await?`、`is_online_local(uid)`、`topic_connection_count_local(t)` | `local_room_count(r)`、`is_online_locally()` | 支持按前缀补全本机变体 |
| 计数严格区分连接数（`connection`）与去重用户数（`online` 或 `member`）；连接属性不缩写；`ctx` 与底层 `Service` 同操作同名同参 | `topic_connection_count_local` 与 `topic_members`、`ws.connection_id()`、`ctx.lookup_task` | 连接数叫 `member_count`、`udp.addr()` | 防多标签页场景混淆连接数与在线人数 |

## 5. 配置键、环境变量与 feature

给新配置命名时按下表选词。填写已有配置时以[配置参考](../reference/CONFIGURATION.md)中登记的原名、路径、类型和单位为准。例如 [子站对账间隔](../../crates/plugins/src/auth/sync/mod.rs)的字段名沿用 `reconcile_interval_secs`，接受整数秒。不要自行去掉单位后缀或填入 `"30s"`。

[Cargo 特性](../reference/CAPABILITIES.md)决定包里编入哪些能力，`server.role` 决定进程承担哪些职责，部署清单里的服务名用于寻址。给容器取名 `worker` 时仍要显式指定 `server.role = "worker"` 才会选择后台角色。

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 时长键值为带单位文本，键名不带单位后缀；操作超时写 `*_timeout`，周期写 `*_interval`，租约写 `lease_duration`，到期写 `ttl`，凭据寿命写 `*_lifetime`，终态保留写 `*_retention`，宽限写 `*_grace`，闲置写 `*idle_timeout` | `fabric.session.retire_timeout`、`residents.placement.lease_renew_interval`、`tasks.results.ttl` | `orders.retry_secs`、`orders.sync_tick`、`orders.token_ttl` | 每种时间概念固定唯一词尾 |
| 字节上限写 `*_bytes`，条数写 `max_<名词>` 或 `max_entries`，批大小写 `batch_size`，窗口写 `*_window`；禁止缩写 `inflight` 或 `rps` | `server.http.max_body_bytes`、`max_in_flight`、`source_requests_per_second` | `orders.max_size`、`max_inflight`、`orders.rps` | 单位清晰且与指标名一致 |
| 子表开关统一叫 `enabled`，放宽与收紧写 `allow_*`、`require_*`，禁写否定式；轮换旧密钥以 `previous_` 开头；同层禁止并存标量 `<x>_id` 与子表 `<x>` | `server.http.h2.enabled`、`fly.accounts.previous_totp_keys`、`fabric.cluster.id` | `disable_audit`、`signing_previous_keys` | 消除双重否定并固定密钥轮换规则 |
| 配置键只经双下划线 `KXED__<NS>__<PATH>` 覆盖；单下划线 `KXED_*` 仅限加载器选择器（`KXED_ENV`、`KXED_CONFIG_DIR`、`KXED_ENV_FILE`）、引导项（`KXED_LOG_FORMAT`、`KXED_BUILD_REVISION`、`KXED_CREDENTIALS_KEY`、`KXED_CREDENTIALS_KEY_FILE`）、镜像构建参数、`KXED_TEST_*`、`KXED_BENCH_*`、xtask 变量与带 `PORT`/`IP`/`SUBNET`/`IMAGE` 的宿主项 | `KXED__APP__KEY: ${KXED__APP__KEY:-}`、`KXED_TEST_SEAORM_DATABASE_URL`、`KXED_BENCH_TASK_NODES` | `KXED__ORDERS__TOKEN: ${KXED_ORDERS_TOKEN:-}`、`KXED_ORDERS_TEST_URL` | 防少写下划线被静默忽略，支持按前缀清测试环境 |
| 用户自定义映射键（队列、具名连接、webhook、监听名）限制为 1..=64 位 `[a-z0-9_]`；CLI 后端简写用 `pg` 等，feature 与测试前缀用完整 `postgres` | `tasks.queues.reports`、`storage-postgres` | `Reports-v2` | 兼容环境变量导出与点分层级解析 |

## 6. 错误码

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 错误码仅用 `[a-z0-9_]`，格式为 `<域>_<情形>`（无域前缀仅限 `invalid_<物>` 与下方四张白名单） | `task_not_found`、`http_client_timeout`、`unauthorized` | `credentials_conflict` | 调用方按前缀判来源、按后缀判处置 |
| 末尾取下方「情形词」，无效输入写 `[<域>_]invalid_<物>`（对象即本域写 `<域>_invalid`），缺可用对象写 `<域>_no_<物>`，不可操作写 `<域>_<物>_un<动词>able` | `state_not_registered`、`signature_invalid`、`task_no_executor`、`task_unreadable` | `payment_error`、`coupon_differs`、`job_panicked` | 统一错误分类后缀 |
| 字段校验 `violations` 规则码、SDUI 文案键、Livecell `error.code` 与 WS 关闭原因分属各自协议空间，不混入 `AppErr` 检查 | `file_type`、`page_gone`、`policy_violation` | 将文案键按 `AppErr` 检查 | 机械检查仅扫描 `with_code` 与 `*code()` |

| 常用情形词对比 | 适用语义与状态码倾向 |
| --- | --- |
| `_unavailable` vs `_not_registered` / `_mismatch` | 外部依赖暂时不可用回 503 `_unavailable`；应用漏注册回 500 `_not_registered`；两端配置或凭据不一致用 `_mismatch` |
| `_conflict` vs `_violation` | 业务状态冲突回 409 `_conflict`；数据库约束冲突沿用 PostgreSQL 术语 `unique_violation`、`foreign_key_violation` |
| `_exceeded` vs `_exhausted`；`_busy` vs `_rate_limited` | 单请求越界用 `_exceeded`，共享预算或重试耗尽用 `_exhausted`；并发槽满用 `_busy`，配额限流用 `_rate_limited` |
| `_unconfirmed` / `_indeterminate` / `_unknown` / `_partially_admitted` | 请求已发出未获确认、结局难判、事务提交未知、多目标仅部分接纳 |

封闭词表与白名单汇总如下：

域词：`auth`、`authentication`、`authorization`、`batch_ingest`、`cache`、`channel`、`client_meta`、`cloudfront`、`command`、`component`、`consensus`、`cookies`、`csrf`、`database`、`device`、`device_lease`、`dispatch`、`dns`、`event`、`feature`、`fly`、`http`、`http_client`、`identity`、`inspect`、`ip`、`ledger`、`livecell`、`mail`、`maintenance`、`mesh`、`migration`、`notify`、`object_store`、`otp`、`password`、`policy`、`presence`、`push`、`rate_limit`、`redis`、`resident`、`rollups`、`rpc`、`search`、`seeder`、`session`、`settings`、`signature`、`site_mount`、`spreadsheet`、`task`、`tenant`、`topic`、`totp`、`webhook`。

情形词：`_unavailable`、`_not_found`、`_not_registered`、`_not_declared`、`_not_leader`、`_not_started`、`_missing`、`_required`、`_taken`、`_mismatch`、`_too_large`、`_too_long`、`_too_short`、`_exceeded`、`_exhausted`、`_timeout`、`_conflict`、`_violation`、`_failed`、`_panic`、`_internal`、`_busy`、`_draining`、`_rate_limited`、`_closed`、`_cancelled`、`_interrupted`、`_superseded`、`_expired`、`_stale`、`_lagged`、`_lost`、`_denied`、`_forbidden`、`_rejected`、`_unsupported`、`_unconfirmed`、`_indeterminate`、`_unknown`、`_not_executed`、`_partially_admitted`、`_settled`、`_business`。

特例：出站上游 5xx 固定用 `http_client_server_error`；无域前缀 `invalid_<物>` 禁接域词，仅 `invalid_password` 例外。

HTTP 通用白名单：`not_found`、`unauthorized`、`forbidden`、`conflict`、`idempotency_conflict`、`rate_limited`、`validation_failed`、`unsupported_media_type`、`not_acceptable`、`file_too_large`、`too_many_fields`、`busy`、`source_busy`、`maintenance`、`closed`、`peer_dead`、`no_route`、`too_large`、`encode_failed`、`app_error`、`random_unavailable`、`request_context_unavailable`、`state_not_registered`、`app_key_missing`、`encrypt_failed`、`decrypt_failed`、`tenant_mismatch`。

账户白名单（auth、identity 与 Fly 共用）：`username_taken`、`password_too_short`、`account_referenced`、`account_transaction_database_mismatch`、`invalid_identity`、`unauthenticated`、`tenant_suspended`、`identity_already_bound`、`identity_retired`、`account_erased_recently`、`reopen_required`、`last_identity_cannot_unbind`、`last_manager_protected`、`required_actions_pending`、`recent_auth_required`、`feature_disabled`。

WebSocket 事件白名单：`bad_body`、`missing_topic`、`not_subscribed`、`unknown_event`、`body_too_large`、`ack_encode`、`hook_timeout`、`reply_too_large`、`relay_not_allowed`。

命令白名单：`usage`、`config`、`unavailable`、`error`、`interrupted`、`cancelled`、`panic`。

## 7. 指标、告警、日志与 span

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 指标格式为 `kxed_<域>_<单数主语>[_<事件>]_<单位>`（`_total`、`_seconds`、`_bytes`、`_limit`）；在途占槽写 `<主语>_in_flight`，持有对象数用复数名词，1/0 开关用形容词或分词 | `kxed_http_request_in_flight`、`kxed_http_request_limit`、`kxed_resident_instances`、`kxed_cache_degraded` | `_requests_inflight`、计数写 `_active`、上限写 `_max_connections` | 遵循 Prometheus 规范，区分计数与 0/1 状态 |
| `_total` 前用单数动词原形、状态名词或形容词（`_reject_total`、`_evict_total`、`_exhaustion_total`、`_unavailable_total`），禁写过去分词 | `kxed_security_reject_total`、`kxed_session_evict_total` | `_rejected_total`、`_evicted_total` | 同一类事件在全仓只保留一种词尾 |
| `/stat` 快照、`*MetricsSnapshot` 与公开计数 getter 对齐指标名（去 `kxed_<域>_` 前缀，getter 保留 `_total`、封闭标签收枚举、耗时累计用 `_nanos_total`）；`stat --remote` 汇总列写 `<段>_<字段>` | `LogGuard::line_drop_total()`、`SecurityMetrics::reject_total(reason)`、`EventMetricsSnapshot::handler_nanos_total` | `rejects("csrf")`、混用 `_micros_total` | 监控指标、CLI 快照与代码读取器同词 |
| 告警名写 `Kxed<域><主语><状态>`，`increase(..) > 0` 事件以过去分词收尾，仅 `Watchdog` 例外 | `KxedTaskCronReconcileFailed`、`KxedHttp5xxRatioHigh` | `KxedOrdersQueueDrop`、`KxedOrdersErrors` | 值班告警名直接映射回指标族 |
| tracing 字段错因用 `error`、原因用 `reason`、操作用 `operation`、整数时长统一用 `_ms` 或 `_secs`（禁写 `detail`、`err`、`op`、`_millis` 或 `?` 打印时长）；span 名用 `<域>.<动作>` | `warn!(error = %e, reason = "timeout", elapsed_ms = ..)`、`task.attempt` | `warn!(err = ?e, elapsed = ?d)`、`orders_sync` | 结构化日志过滤与 OTel 命名一致 |

显式框架级日志 target 清单：

| 显式 target | 输出内容 |
| --- | --- |
| `kxed::access` / `kxed::config` | 业务端口逐请求访问日志；配置加载完成报告与非严格模式未知段告警 |
| `kxed::plugin` / `kxed::runtime` | 插件启停与受管任务生命周期；监听绑定、公网暴露策略、TLS 重载与代理提示 |
| `kxed::livecell` / `kxed::livecell::admin` | Livecell、SDUI 与 Fly 运行日志；Fly 管理操作与命令授权变更审计事件 |
| `kxed::mailbox` / `kxed::webhook` / `kxed::stat` / `kxed::i18n` | 信箱无路由或排空超时；未登记 webhook 提示；`stat` 回退管理端口；多语言缺键异常 |

封闭指标标签词表与告警后缀词表：

| 类别 | 允许词表 |
| --- | --- |
| 动作、结局与原因标签 | `outcome`、`reason`、`operation`、`phase`、`state`、`source`、`target`、`scope`、`limit`、`direction` |
| 协议、路由与业务标识标签 | `protocol`、`mode`、`trigger`、`name`、`guard`、`index`、`channel`、`queue`、`locale`、`class`、`method`、`route`、`peer`、`key`、`surface`、`le` 及 `kxed_build_info` 的六个版本与修订号标签 |
| 一次性事件告警后缀 | `Failed`、`Rejected`、`Dropped`、`Stalled`、`Retired`、`Reaped`、`Skipped`、`Cancelled`、`Forced`、`Settled`、`Released`、`Jumped`、`Panicked`、`Skewed`、`Mismatched`、`DeadLettered`、`Saturated`、`Sustained` |
| 持续速率或 gauge 告警后缀 | `Failing`、`RatioHigh`、`RatioCritical`、`LatencyHigh`、`LagHigh`、`WaitHigh`、`Stuck`、`Growing`、`ProcessLocal`、`NotReady`、`Unavailable`、`Degraded`、`Undersized`、`OverCapacity`、`NeverPrimed`、`Down`、`Absent`、`Declined`、`Mismatch`、`Silent`、`NearLimit` |

## 8. 运维命令与参数

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 路径格式为 `<域> [<子对象>] <动作>`（小写 kebab-case），单段仅留给内建命令，末段取自固定动作表 | `auth session revoke`、`fly member update` | 应用自定义单段命令 `export` | 保持「对某域某对象做某动作」的一致结构 |
| 删除动词分工：实体 `delete`、关系 `remove`、死信 `purge`、过期清理 `prune`、凭据 `revoke`、在途任务 `cancel`、两步验证 `reset`；逐行表叫 `status`，聚合数叫 `stat` | `fly member remove`、`auth session prune`、`search status`、`session stat` | `shop member delete` | 从动词准确预判数据变更范围 |
| 必填目标用位置参数（`--id` 专指账户 ID），分页固定 `--limit` 加 `--after`，批量 retry/purge 强制 `<id>...` 与 `--all` 二选一 | `fly tenant create <TENANT> <NAME>`、`notify dead retry --all` | 无参默认操作全表、`--offset` | 防手误全表操作并统一翻页习惯 |
| JSON 动作结果字段用过去分词（如 `retried`、`rekeyed`），单对象改状态回显状态字段；破坏性命令必须标 `destructive` | `fly user delete`（标 `destructive`） | 未标 `destructive` 的 `purge` | 保障脚本解析与交互终端防误删提示 |

允许的命令末段动作词：动词 `add`、`cancel`、`check`、`create`、`delete`、`describe`、`disable`、`down`、`enable`、`fresh`、`import`、`issue`、`list`、`pause`、`plan`、`prune`、`purge`、`refresh`、`rekey`、`remove`、`reset`、`restart`、`resume`、`retry`、`revoke`、`run`、`seed`、`show`、`start`、`stop`、`touch`、`up`、`update`；名词动作 `status`、`stat`、`password`；客户端生成目标语言 `ts`、`java`、`php`。

## 9. 测试与文档文件

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 测试函数名为描述可观察契约的英文短句（禁加 `test_`、`should_`、`it_`，统一拼写 `round_trip`，两词以内仅限 `<角色>_entry`）；共享真实存储用例写 `shared_<database\|redis>_*` 并标 `#[ignore]` | `a_child_panic_is_a_typed_failure_and_does_not_break_later_work`、`shared_database_contract` | `test_orders`、`frames_roundtrip` | 测试失败报告仅凭名字即可读懂契约 |
| 包内单测仅限 `tests.rs`、`<模块>/tests/{mod,<主题>}.rs` 或同目录 `<x>_tests.rs`；辅助模块固定叫 `support` 或 `<主题>_support` | `check.rs` 配 `check_tests.rs`、`tls_support.rs` | `backend_tests/`、`test_utils.rs`、`helpers.rs` | 杜绝散乱的测试文件结构 |
| 独立文档写 `UPPER-KEBAB.md`，目录入口写 `README.md`，教程写 `docs/guide/NN-<kebab-topic>.md`（索引文字严格等于 H1 或冒号前主标题），脚本写 `<kebab>.sh` | `RELIABILITY.md`、`10-tasks.md`、`wait-app-endpoints.sh` | `reliability_notes.md`、`wait_app.sh` | 保持全站导航、编号与脚本风格统一 |

## 10. 浏览器侧名字

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| Livecell 接线属性写 `data-livecell-*`；跨组件共享状态与档位（含 `active`、`busy`、`size`、`theme`）写 `data-kxed-*`；单组件内部状态使用无前缀状态属性（`data-state`、`data-variant` 等） | `data-livecell-click`、`data-kxed-active`、`data-kxed-readonly`、`data-state` | `data-active`、`data-kxed-variant` | 清晰划分运行时协议、全局主题钩子与局部状态 |
| CSS 类名写 `kxed-<组件>[-<部件>]`，设计变量写 `--kxed-<token>`；多选已选项与 `Tag` 中文统称「标签」、关闭按钮称「移除键」（代码用 `tag`，与 `Chip` 区分） | `kxed-tag-close`、`--kxed-primary-light` | `lightFilterTrigger`、混称胶囊或药丸 | 避免污染宿主页面样式并统一组件术语 |

## 11. 例外表

本节所有子表第一列的行内代码与 `tools/xtask/src/code_shape/naming/exceptions.rs` 逐项对齐，由 `docs-check` 自动核验不缺不漏。

### 11.1 错误、上下文与类型后缀例外表

| 名字 | 豁免的规则 | 理由 |
| --- | --- | --- |
| `AppErr` | 错误类型以 `Error` 结尾 | 核心依赖方向规则直接点名的全仓高频 HTTP 错误类型 |
| `Reject`、`RemoteRejection` | 错误类型以 `Error` 结尾 | 按变体匹配的跨节点投递与远端执行准入拒绝结论 |
| `TaskFailure`、`SideEffectFailure` | 错误类型以 `Error` 结尾 | 实现 `CallFailure` 的带分类执行结局，与 `FailureClass` 同词族 |
| `ValidationRejection` | 错误类型以 `Error` 结尾 | `Valid<..>` 提取器拒绝类型，对齐 axum `JsonRejection` 惯例 |
| `Exit` | 错误类型以 `Error` 结尾 | 命令进程退出码载体，对齐标准库 `ExitCode` |
| `AuthContext`、`RequestContext`、`TraceContext`、`KxedSsrContext`、`KxedSsrHydrateContext` | 上下文以 `Ctx` 结尾 | 沿调用链与 SSR 脱水契约传递的纯数据载体，采用行业通行名与 JSON 契约名 |
| `RouteAuthDecl` | 不缩写 | Cedar 路由级授权声明原语，公开 prelude 与文档已稳定引用 |
| `PluginBuild`、`PluginRun`、`PluginStop` | 上下文以 `Ctx` 结尾；仅用访问器取句柄 | 对应插件三类阶段，无 `AppCtx` 扩展访问器，固定调 `require_state` |
| `Seed` | 上下文以 `Ctx` 结尾 | 表达「单次数据播种事务」，全仓示例与文档统一写 `seed: &Seed<'_>` |
| `LivecellAppCtx` | `Ctx` 后缀仅用于执行上下文参数 | 页面与服务在启动前持有、启动后注入 `AppCtx` 的延迟槽位 |
| `AssetSource`、`AssetDescriptorSource` | 枚举不以 `Source` 结尾 | 对应 HTML `src` 语义，表达静态资源的加载来源 |
| `SchemaSource` | 结构体不以 `Source` 结尾 | 按 `ClosureCtx` 动态产出 `Schema` 的类型擦除装箱结构 |
| `ChannelParams` | 公开类型不写 `Params` | 频道模式路由参数提取结果，对齐 axum 路由参数叫法 |
| `Size`、`OverlaySize`、`columns_sm`、`columns_md`、`columns_lg`、`column_span_sm`、`column_span_md`、`column_span_lg` | 不缩写；分类枚举带域前缀 | 控件与浮层尺寸档位对应 `data-kxed-size` 取值，`_sm/_md/_lg` 对应响应式布局断点 |

### 11.2 包名、工具、指标与命令例外表

| 名字 | 豁免的规则 | 理由 |
| --- | --- | --- |
| `kxed`、`kxed-bench`、`kxed-fuzz`、`xtask`、`kxed-livecell`、`kxed-i18n` | 包名由目录推导 | 宿主本名、工具包惯例与 Livecell/i18n 既有分层 |
| `kxed-client-core`、`kxed-tauri`、`kxed-webview` | 包名由目录推导 | 独立客户端工作区 `clients/` 下的内核与多端宿主适配器包 |
| `gate::release` | xtask 子命令以模块名开头 | `release` 与 `gate` 共用步骤调度器，作为同模块的独立入口 |
| `.github/`、`.claude/` | 文档文件名 `UPPER-KEBAB.md` | 遵循 GitHub 与 Claude Code 平台固定文件名约定 |
| `tools/xtask/src/docs_check/renames/` | 测试与基准变量前缀限制 | 该目录专门收录已废弃的历史旧名以供门禁拦截 |
| `KXED_BROWSER_CHROME` | `benchmark/` 下变量以 `KXED_BENCH_*` 开头 | 宿主机 Chrome 路径，由 `doctor`、门禁端到端与浏览器基准共用 |
| `Watchdog` | 告警名以 `Kxed` 开头 | Alertmanager 死人开关心跳告警的行业标准命名 |
| `app_error` | 错误码不以 `_error` 结尾 | HTTP 通用白名单中表示未分类应用错误的兜底码 |
| `cache.time_to_idle` | 闲置期限写 `*_idle_timeout` | 沿用底层 Moka `time_to_live` 与 `time_to_idle` 的成对术语 |
| `identity.policy.credentials.oauth.telegram_max_age_secs`、`identity.policy.credentials.totp.pending_ttl_secs`、`identity.policy.sessions.app_device.absolute_ttl_secs`、`identity.policy.sessions.app_device.idle_ttl_secs`、`identity.policy.sessions.guest.absolute_ttl_secs`、`identity.policy.sessions.recent_auth_ttl_secs`、`identity.policy.sessions.session_ticket_ttl_secs`、`identity.policy.sessions.web.absolute_ttl_secs`、`identity.policy.sessions.web.idle_ttl_secs`、`identity.policy.sessions.web.last_seen_throttle_secs`、`identity.session_read_cache_ttl_secs` | 时长键值为带单位文本，键名不带单位后缀 | `identity` 配置字段接受整数秒，键名与源码字段一致 |
| `seaorm` | 不用底层库名；存储写 `Sql*Store` | `SeaOrmPlugin` 与 `SeaOrmStore` 直接暴露 SeaORM 实体与连接模型 |
| `authz` | 单包单一域名词 | 授权相关标识可用 `authz`。Cedar 配置由 `auth` 负责，见[授权参考](../../crates/plugins/docs/AUTHZ.md) |
| `tasks`、`residents`、`health_checks`、`webhooks`、`templates`、`static_files` | 配置段名取单数域词 | 已稳定发布的复数配置段名 |
| `kxed_placement_`、`kxed_fabric_placement_`、`KxedPlacement` | 指标与告警域取包名 | `placement` 为横跨 Fabric 与 Resident 的独立可观测域 |
| `cron`、`migrate`、`db` | 运维命令首段取包域词 | `cron` 独立于队列管理，`migrate up` 与 `db seed` 为通行运维口令 |
| `kxed-gates`、`kxed-saturate`、`kxed-surfaces` | 多二进制带单一领域名 | 横跨全能力面的综合门禁、饱和与性能面驱动 |
| `tests/runtime` | 测试目标按主题命名 | 仓库根黑盒进程测试目录的既有固定布局 |
| `crates/smoke/` | 命令末段取固定动作词表 | 仅用于进程测试的内部夹具二进制，不编入业务应用 |

### 11.3 同名类型、DSL 与宏展开例外表

| 名字 | 豁免的规则 | 理由 |
| --- | --- | --- |
| `AccountService` | 单概念单名字 | Fly 架构边界契约固定的账户服务 trait 名 |
| `kxed::command::{Table, Record}` | 工作区内无同名公开类型 | CLI 表格输出与 SDUI 表格组件分属独立导入面，已登记在 [GLOSSARY](../reference/GLOSSARY.md#table-与-record) |
| `kxed::plugins::notify::Notification` | 工作区内无同名公开类型 | 通知渠道契约与页面右上角轻提示分属独立导入面，已登记在 [GLOSSARY](../reference/GLOSSARY.md#notification) |
| `Denied`、`Forbidden` | 单概念单名字 | Fly 业务层用 `Denied`，runtime 与 SDUI 跟随 HTTP 403 用 `Forbidden`，边界见 [GLOSSARY](../reference/GLOSSARY.md#denied-与-forbidden) |
| `insert`、`remove`、`flush`、`invalidate`、`put`、`head` | 删除与读取动词分类 | 薄包装上游 `tower-sessions`、`moka` 与 `object_store` 句柄时保留原方法名 |
| `bridge_event`、`cacheable_page`、`guard`、`migrate`、`migrate_of`、`page`、`seed`、`seed_of` | `*Plugin` 构建方法以 `with_` 开头 | 每次调用追加登记一项资源而非覆盖配置字段，属于装配动作 DSL |
| `TreeNode::disabled_if` | 组件条件开关不收裸 `bool` | 无渲染上下文的纯数据树节点，在事件处理中按布尔值联动 |
| `Rule::not_in` | `_in` 仅用于给定上下文求值 | 集合排除校验规则名（肯定式因避让关键字写 `in_values`） |
| `Handles::handle`、`Resident::Error`、`TaskSpec::Error` | 编译报错路径说明 | 用户实现的公开契约成员，rustc E0277 附注行会打印其定义路径 |
| `erased_entry`、`ErasedCommand`、`CommandArg`、`ConfigCheckOutcome`、`HandlesAttribute`、`anon_assoc`、`dispatch_local_until`、`dispatch_reply_bytes` | 内部符号命名规则 | 过程宏展开引用的隐藏桥接符号，解读见 [macros README](../../crates/macros/README.md#e0277-编译诊断说明) |
| `TaskErrorIsSerializable`、`TaskErrorMustBeSerializable`、`ResidentErrorCrossesProcesses`、`ResidentErrorMustCrossProcesses`、`DispatchReplyCrossesProcesses`、`DispatchReplyMustCrossProcesses`、`ConfigSectionIsDeserializable`、`ConfigSectionMustDeserialize` | 内部符号命名规则 | 过程宏生成的私有诊断标记 trait 与守卫结构，承载 `on_unimplemented` 首行中文友好报错 |

## 12. 机械检查的出处

机械规则误报时应精确收窄检查逻辑，禁止整文件跳过；确属合理例外的符号统一加入 `exceptions.rs` 并在第 11 节说明理由：

| 检查内容 | 所属门禁步骤 | 规则源码位置 |
| --- | --- | --- |
| 包名、示例二进制路径、feature kebab-case 与 `storage-<db>` 映射 | `manifest-check` | `tools/xtask/src/manifest_check/naming.rs` |
| 禁用泛化模块名、类型与模块名对齐、测试文件与 `support` 布局 | `code-shape` | `tools/xtask/src/code_shape/naming/modules.rs` |
| 类型禁用缩写后缀、`Error`/`Config` 后缀、`*Source`、`Kind`/`Mode`/`Policy` 前缀 | `code-shape` | `tools/xtask/src/code_shape/naming/types.rs` |
| `_of`、`_in`、`_for`、`_error_of`、`into_*_error` 参数与返回约束，禁 `_with_timeout`、`_locally`、裸 `localized` | `code-shape` | `tools/xtask/src/code_shape/naming/methods.rs` |
| `trusted` 免检构造器强制 `_unchecked` 后缀；布尔方法谓词前缀 | `code-shape` | `tools/xtask/src/code_shape/naming/unchecked.rs`、`predicates.rs` |
| Builder `with_`/`without_` 一致性、`_using` 互斥、SDUI/Fly 组件开关形态 | `code-shape` | `tools/xtask/src/code_shape/naming/setters.rs`、`switches.rs` |
| 整数时长后缀 `_ms`/`_secs`、`stat` 汇总列名、tracing 字段名与计数 getter `_total` | `code-shape` | `tools/xtask/src/code_shape/naming/durations.rs`、`stat_totals.rs`、`fields.rs`、`counters.rs` |
| 测试函数命名、`KXED_TEST_*`/`KXED_BENCH_*` 变量、点分 span 表与 `data-kxed-*` 属性 | `code-shape` | `tools/xtask/src/code_shape/naming/cases.rs`、`vars.rs`、`spans.rs`、`xtask_commands.rs`、`browser.rs` |
| 例外表与开关状态词核对、文档与脚本名、教程索引 H1 对齐 | `docs-check` | `tools/xtask/src/docs_check/naming_exceptions.rs`、`doc_names.rs`、`guide_pages.rs` |
| 环境变量、配置键、错误码词表、指标词形、告警名与运维命令动词 | `docs-check` | `tools/xtask/src/docs_check/env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`alerts.rs`、`command_verbs.rs`、`command_names.rs` |

其余依赖业务语义区分的规则（单包域词一致性、`connection` 与 `member` 计数对象、显式日志 target 及平行类型对齐）在代码审查时对照本文核验。
