# 命名规范

本文规定 kxed 全仓的命名：crate 与目录、公开类型、方法、ctx 访问器、配置键、环境变量、feature、错误码、指标、告警、日志字段与 target、运维命令、测试与文档文件、浏览器侧的 data 属性。新增或改名之前先查对应的一节与第 11 节例外表。

名字用业务与行业通行的叫法。Rust 写法参照 Rust API Guidelines，用户面叫法参照 Laravel。每条规则给一个正例、一个反例和理由；标「机械」的规则由 xtask 拦截，出处见第 12 节。

总原则：

- 一个概念只用一个名字，一个名字只表达一个概念。
- 一个 crate 只有一个域名词。错误码前缀、`kxed_<域>_` 指标前缀、告警名 `Kxed<域>` 与运维命令首段都用这个词；配置段的单复数与命令首段的例外见例外表。日志 target 跟随 crate 的模块路径，见第 7 节。
- 某个写法已经是多数派、语义也成立时不为统一去改它，只改违反下列规则的名字。

## 1. crate、package、二进制与目录

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| package 名从目录推出：`crates/<d>` 与 `capabilities/<d>` 是 `kxed-<d>`，`plugins/<d>` 是 `kxed-plugin-<d>`，plugin 私有子 crate 是 `kxed-plugin-<d>-<子目录>`，没有根 crate 的家族 `plugins/<家族>/<层>` 是 `kxed-<家族>-<层>`、其中 `plugin` 层是 `kxed-plugin-<家族>`，`examples/<d>` 是 `kxed-example-<d>`，`fixtures/<d>` 是 `kxed-<d>`。（机械） | `kxed-plugin-object-store`、`kxed-plugin-seaorm-macros`、`kxed-livecell-sdui` | fixture 目录 `orders` 里的 package 叫 `orders-consumer` | 看路径就能写出 `cargo -p` 的参数，前缀说明这个包是可注册的 Plugin、capability 还是独立库 |
| 二进制名等于 package 名，示例不写改名的 `[[bin]]`。一个 package 有多个二进制时（benchmark）叫 `kxed-<领域>-<角色>`，源码放在 `src/bin/<名字去掉 kxed- 后的 snake_case>/main.rs`；fuzz target 按 cargo-fuzz 惯例放在 `fuzz/fuzz_targets/<名字>.rs`。（机械，「带领域」一项除外） | `kxed-resident-orchestrator` 对应 `src/bin/resident_orchestrator/main.rs` | 示例里 `[[bin]] name = "kxed-orders"`；`kxed-bench-diff` 放在 `src/bin/diff/` | 一个产物只有一个名字，示例二进制不占用 `kxed-plugin-*` 与 `kxed-<能力>` 的名字空间 |
| feature 名是 kebab-case。facade feature 写 `<plugin 或能力短名>-<内层 feature>`，内层的 `storage-<db>` 在 facade 里去掉 `storage-`；crate 内的存储后端 feature 写 `storage-<db>`，不写 `<库名>-<db>`，TLS 变体写 `tls`、`tls-ring`。（机械） | facade 的 `task-postgres` 转发 `kxed-task/storage-postgres`，`livecell-fly-seaorm` 转发 `kxed-plugin-livecell/fly-seaorm`；`kxed-livecell-fly` 的 `storage-postgres` | 下划线写法 `orders_export`；facade 的 `livecell-orders` 转发 `kxed-plugin-livecell/order-pages`；plugin 内选 SQL 驱动的 `seaorm-postgres` | 看 facade 名就能推出它打开的内层 feature |
| 模块名是主类型名的 snake_case，词之间不省略下划线；一类有多种组件的家族模块用复数，单个概念用单数；不用 `errors`、`utils`、`util`、`helpers`、`misc`、`common` 做生产模块名。（机械，单复数一项除外） | `fields/code_editor/` 对应 `CodeEditor`；`widgets`；`mod error` | `fields/dateinput/` 对应 `DateInput`；`mod utils` | 看到类型名就能找到文件 |
| 扩展 trait 与 bool 状态 trait 放在所属 crate 的 `src/ctx.rs`，见第 4 节 | `plugins/cache/src/ctx.rs` | `src/app_ext.rs` | 找 `ctx.<方法>` 的定义只看一个文件 |
| 一组运维命令的集合模块叫 `commands`，`command` 只用于命令模型或单条命令 | `plugins/session/src/commands.rs`；`crates/core/src/command/` | 把整组命令放进 `command.rs` | 两个词已经按这个含义区分 |
| xtask 子命令是 kebab-case，以实现模块名（snake 换成 kebab）开头，入口函数叫 `run`。（机械） | `code-shape` 调 `code_shape::run`；`kustomize-prepare` 调 `kustomize::prepare::run` | `orders-smoke` 调 `smoke_orders::run`；入口叫 `run_cli` | 看命令名就能找到实现 |

## 2. 公开类型与 trait

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 同一个 plugin 或 capability 的公开类型共用一个域词 D：`DPlugin`、`DConfig`、`DCapability`、`DError`、`DMetrics`、`AppCtxD` | `CachePlugin`、`CacheConfig`、`CacheError`、`AppCtxCache` | `OrdersPlugin` 配 `PurchaseConfig` | 知道 plugin 名就能推出它的配置、错误与 ctx trait |
| 实现或 derive `ConfigSection` 的类型以 `Config` 结尾。`Settings` 只用于校验过、能直接构造、没有 `Deserialize` 的运行期参数；`Options` 用于按次传入的选项包，不写 `Opts`、`Params`。（机械） | `SearchConfig` 与 `SyncSettings`；`LoginOptions` | `ReportSettings` 带 `Deserialize` 却当配置段；配置段叫 `ExportSection` | derive 推导 namespace 时只去掉 `Config` 后缀 |
| 公开错误类型以 `Error` 结尾，例外见例外表。（机械：实现 `std::error::Error` 或 derive `Error` 的 `pub struct` 与 `pub enum`，实现写在同一文件；只用作 `Result` 错误位、不实现 `Error` 的类型靠审查） | `HttpClientError`、`CodecError`、`RateQuotaError`、`WebhookSecretError` | `PaymentErr`、`InvalidQuota` | 与 std 的 `ParseIntError` 和 Rust API Guidelines 一致，按 `Error` 后缀能搜出全部错误类型 |
| 公开名字不缩写：写 `Future` 不写 `Fut`，登记项写 `Registration` 不写 `Reg` 或 `Decl`，计数快照写 `MetricsSnapshot` 不写 `Stats`。（机械） | `DispatchFuture`、`TaskRegistration`、`CommandRegistration`、`ResidentMetricsSnapshot` | `OrderFut`、`WebhookReg`、`JobDecl`、`CartStats` | 宏展开出错时这些名字出现在报错里 |
| framework 传给 handler 或 hook 的执行上下文以 `Ctx` 结尾，参数名写 `ctx`，SDUI 与 Fly 收 `ClosureCtx`、`RenderCtx` 的公开函数同样写 `ctx`；自带无参 `render()` 的组件，收 ctx 的同一次渲染写 `render_with_context(ctx)`；只携带数据、沿调用链传递的值类型用行业名 `Context`，只有 `RequestContext` 与 `TraceContext`；Plugin 的三种上下文与 seeder 的上下文见例外表。（机械：`Context` 后缀；参数名 `ctx` 靠审查） | `AppCtx`、`TaskCtx`、`MountCtx` | `ExportContext` 作为 hook 参数 | `AppCtx` 是全仓最核心的名字，同类上下文都跟它一致 |
| 存储 trait 叫 `<Domain>Store`，实现叫 `<Backend><Domain>Store`，Backend 用 `Memory`、`Sql`、`Redis` 这类配置值的叫法，不用库名；type-erased 包装叫 `Shared<Trait>`；以 SeaORM 实体与连接实现的参考实现沿用库名前缀，见例外表的 `seaorm` 一行 | `AuthStore`、`MemoryAuthStore`、`SharedAuthStore` | 用缓存库名命名的 `QuickCacheStore` | 名字与 `backend = "memory"` 一致，换实现库时公开名字不变 |
| 选择后端的枚举叫 `<Domain>BackendKind`，选择 search 引擎的叫 `SearchEngineKind`，其他分类枚举叫 `<Domain>Kind`，都带域前缀。（机械） | `CacheBackendKind`、`SearchEngineKind` | 裸 `Kind`、`BackendKind` | facade 按 plugin 平铺导出，裸名在 use 列表里分不清来源 |
| 封闭的冲突处置与准入处置用 `Policy`，显示、运行模式和开关用 `Mode`；名字前面写它所处置或选择的对象，facade 平铺导出的配置取值写 crate 域词。（机械：不写裸 `Mode`、`Policy` 的 `pub enum` 与 `pub struct`；对象词与域词靠审查） | `UniquePolicy`、`ExclusivePolicy`；`ThemeMode`、`TaskMode`、`LivecellSwitchMode` | 同一 crate 里 `RetryMode` 与 `UniquePolicy` 回答同一类问题；经 facade 平铺导出、只说形态的 `ToggleMode` | 同类处置只用一个词，平铺导出后仍看得出属于哪个配置 |
| `<X>Source` 只用于提供 X 的 trait 与它的 type-erased 包装 `Shared<X>Source`，表示来历的枚举用 `<X>Origin`。（机械：`pub enum` 与不以 `Shared` 开头的 `pub struct`） | `TenantSource`、`SharedRecordSource`；`TaskOrigin`、`ErrorOrigin` | 来历枚举 `InvoiceSource` | 一个后缀只表达一种含义 |
| 已提交工作的引用叫 `Handle`（沿用 tokio JoinHandle），可寻址 actor 的引用叫 `Ref` | `TaskHandle`；`ResidentRef` | 把会话读取器叫 `SessionHandle` | 两者都是行业通行叫法 |
| 一个类型只有一个公开名字，`pub type A = B` 只用于 rustdoc 写明用途的作用域别名 | `RouteGroup = Router<Grouped>` | `OrderPool = DatabaseConnection` | 一个概念只有一种写法 |
| workspace 内不出现两个同名的公开类型或 trait；同一业务概念的平行实现登记在 [GLOSSARY 的平行类型](GLOSSARY.md#平行类型)，共有的字段与变体同名同义，各自独有的字段写进登记，同名不同义的改名 | `TotpRekey` 在 auth 与 Fly 两份，字段一一对应；`DeadLetter` 在 task、notify、search 三份，共有 `id` 与 `failed_at` | 两个签名不同的 `AppCtxOrders` | 按名字搜索得出的结论不应取决于导入了哪个 crate |
| SDUI 的表单组件以 `Form` 结尾 | `LoginForm`、`TotpSetupForm` | 表单组件叫 `ProfileEdit` | 与 auth 的同名服务区分开 |
| 应用的 Resource 用业务对象的复数名词；Fly 内置的 Resource 以 `Resource` 结尾 | 应用的 `Articles`、`Orders`；内置的 `MembersResource`、`UsersResource` | 应用把订单 Resource 叫 `OrdersResource`；内置成员页叫 `Members` | 应用的类型名就是导航里的业务名；内置类型带后缀，不与应用自己的 `Members` 或 `FlyAccounts` 这类句柄撞名 |

两步验证的用户面用词是 `two_factor`，与 Laravel Fortify 一致：`TwoFactorLogin`、`ctx.two_factor_login()`、`TwoFactorAccounts`、`FlyTwoFactor`、`ctx.fly_two_factor()`、错误码 `invalid_two_factor`。专指 TOTP 时用 `totp`：`TotpSetupForm`、`totp_invalid_code`。中文的界面文案、文档与注释统一写「两步验证」，与 Fly 界面的 `fly-account-two-factor` 一致，不写「第二因素」「二次验证」；专指 TOTP 本身时写 TOTP 或「验证器」（「丢失验证器」「验证器密钥」）。

## 3. 方法与函数

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| `_of` 只表示「参数的 X」：由参数推出的值、属性或映射结果；按 id 操作记录时不用 `_of`。跨 crate 的错误映射按方向取名：进 `AppErr` 写 `<来源>_error_of(err)`，返回 `AppErr`；出 `AppErr` 的自由函数写 `into_<目标>_error(err)`，收能转成 `AppErr` 的值、返回目标错误，它是自由函数，不是消耗 self 的 `into_x` 方法；都不写调用场景，不用 `_from` 后缀。（机械：生产代码里 `_of` 函数的第一个参数不叫 `id` 或 `*_id`，类型也不是 `i64`、`u64`；`x_error_of` 返回 `AppErr` 且 `x` 不是 `app`、`app_err`；没有 receiver 的 `into_x_error` 参数含 `AppErr`、返回值不含；不声明 `_error_from` 函数） | `digest_of(name, id)`、`ctx.db_of("reporting")`、由 viewer 推出的 `accounts.actor_of(&viewer)` 与 `accounts.member_role_of(&viewer)`；收 Redis 客户端错误的 `redis_error_of`、收 `RuntimeError` 的 `runtime_error_of`、得到 `LiveError` 的 `into_live_error`、得到 `ResourceError` 的 `into_resource_error` | `orders.cancel_of(42)`；收 `CallFailure` 却写 `AppErr` 一侧的 `app_error_of`；收 `AccountError` 却按登录场景叫 `sign_in_error_of`；得到 `LiveError` 却按进 `AppErr` 的 `<来源>_error_of` 形状取名，与同 crate 的 `runtime_error_of` 读不出方向差别；同一类映射另写 `live_error_from` | `.map_err(f)` 处只看名字就知道是转进还是转出；跨 crate 的错误映射受依赖方向与孤儿规则限制，不能写成 `From` |
| 按名字选实例（guard、具名连接）的方法只用后缀 `_of`：`x_of(name)` 是缺省实例 `x()` 的具名版本，名字是第一个参数，其余参数照抄 `x`。按 guard 名选实例的参数收 `impl AsRef<str>`（auth 的 `_of` 入口、`AuthConfig::stateful_of` 与 `AuthGuards` 的 `get`、`is_declared`、`login_page`），dyn trait 的方法不能带泛型参数，收 `&str`；构造寻址值的 `Uid::of`、`Recipient::user_of` 与构造绑定 guard 对象的 `new`、`with_guard` 同样收 `impl AsRef<str>`。（机械：有 receiver、第一个参数叫 `guard` 或 `name`、不另收 `Duration` 的方法不以 `_for` 结尾） | `ctx.identity_of("admin")`、`ctx.require_identity_of(guard)`、`ctx.is_identity_unavailable_of(guard)`、`ctx.grants_of(guard)`、`ctx.db_of("reporting")`、`ctx.transaction_of(name, attempts, work)`、`ctx.auth_sessions_of(guard)`、`ctx.two_factor_login_of(guard)`、`ctx.totp_setup_of(guard, accounts)`、`AuthConfig::stateful_of(guard)` | `ctx.cache_for("sessions")` 与 `ctx.db_of("reporting")` 并存；`ctx.reporting_db()` | 缺省与具名入口只差一个后缀，补全 `_of` 就能列出全部具名入口；`_for` 只留给指向目标与限时的变体 |
| 寻址值的构造器按收件对象取名：登录用户写 `Uid::of(guard, subject)` 与 `Recipient::user_of(guard, subject)`，同一用户的两个值参数顺序相同；非用户实体（订单、团队这类 `kind` 加 `id`）的收件人构造器写 `Recipient::entity(kind, id)`，不与 `Uid::of` 同形 | `Uid::of(&guard, "42")`、`Recipient::user_of(&guard, "42")`、`Recipient::entity("team", "7")` | 表示实体的收件人构造器也叫 `of(kind, id)`，与表示登录用户的 `Uid::of(guard, subject)` 同形，传 `("user", ..)` 要到发送时才报错 | 两个形状相同的构造器读者分不清哪一个指用户，按名字就能看出 |
| `require_X` 是 `X`、`has_X` 或 `find_X` 的 Result 版本，缺失或不满足时返回固定的 HTTP 错误；`require_<名词>` 取值，`require_<条件>` 断言并返回 `()`。另外只用于 layer 构造器（`require_role(role)`、`require_recent_auth(max_age)`）与 `PluginDeclaration` 的依赖声明。只取句柄、不做判定的方法不加 `require_` | `ctx.state()` 与 `ctx.require_state()?`；`ctx.require_role(r).await?`；`accounts.admin()?` | 只取管理句柄的 `require_console()` | 读者看到 `require_` 会理解成「不满足就拒绝」 |
| 按另一个键查找单条记录写 `find_by_<key>` 或 `get_by_<key>`，按键取一组写 `<复数名词>_by_<key>`；`find_*` 查存储并返回 `Result<Option<Record>>`；`lookup` 只用于把 id 解析成句柄、找不到算错误变体。查询方法不叫 `show`，也不把 CLI 动词带进方法名 | `accounts.find_by_username(u)`、`store.find(&viewer, id)` 返回 `Option`，返回账户 id 的 `find_user_id(username)` 与返回角色的 `find_role(user, tenant)`；按名字取一组的 `tasks.cron_schedules_by_name(..)` | `show_order_by_id(id)`；返回 `Option<i64>` 的 `find_order` | 与 SeaORM `find_by_id`、Laravel `find`/`findOrFail` 对应 |
| 审计日志与成员守卫里代表这次操作的调用者的参数、字段与方法写 `actor`，与配置 `audit.actor_id_type`、错误码 `invalid_actor` 同词；`operator` 只指运维（`Operators`、`with_operators`、运维角色），私有参数同样如此，公开 API 不用 `caller`。`actor` 的类型按出处不同：审计里是 `audit::Actor`（guard 加 subject），Fly 管理面与成员守卫里是 `FlyActor`（`ManagerGuard::with_actor` 收它，`ManagerGuard::actor()` 读回同一个值），`kxed::livecell::admin` 日志字段是它的账户 id（`actor.id()`），见 [GLOSSARY 的多义词](GLOSSARY.md#actor)；调用者在租户里的角色写 `actor_role`（`ManagerFacts::actor_role`、`check_grant` 的参数），不写裸 `actor`。守卫写全称：选用户体系的 setter 叫 `with_guard`，换成员守卫的叫 `with_manager_guard`，收 `ManagerGuard` 的参数叫 `manager_guard` | `FlyAccounts::admin_for(actor)`、`ManagerGuard::with_actor(actor, roles)`、`ManagerGuard::actor()`、`ManagerFacts::actor_role`、`kxed::livecell::admin` 日志的 `actor` 字段 | 审计字段叫 `operator`，同一 crate 里 `Operators` 却指运维范围；同一个调用者在守卫的 builder 上叫 caller、在 getter 上叫 `actor()` | 一个概念一个词，读到 `operator` 就知道是运维 |
| auth 与 Fly 两套账户表上的同一操作用同一个名字：按 id 操作写 `<verb>_user(id)` 或 `set_<field>(id, ..)`，作用于当前登录者的带 `current` | `set_disabled`、`set_password`、`reset_totp`、`delete_user`、`delete_user_within`、`list_users`；`delete_current_within` | 一边叫 `remove_account(id)`，另一边叫 `delete_user(id)` | 运维脚本与 [LAYOUT 的账户对照表](LAYOUT.md) 同时管理两张表 |
| 布尔谓词以 `is_`、`has_`、`can_`、`should_` 开头，表示可能性时用 `may_`（`CallFailure::may_have_executed`），或用第三人称动词（`accepts`、`allows`、`exists`、`covers`、`holds`、`matches`、`contains`）；返回 `Result<bool>` 的判定也一样，`validate*` 只用于返回 `Result<()>` 的校验。改变状态后返回「是否生效」的方法以动作动词开头（`set_work_intake`、`begin_mapping`、`insert_if_absent`、`cancel_round`）；`verify`、`authorize` 读作判定，不当动作首词。（机械：生产代码里返回 `bool` 的 `pub fn` 与 `pub trait` 块内的方法，fuzz 入口除外，第三人称动词只认 `predicates::THIRD_PERSON` 登记的词；`Result<bool>` 靠审查） | `is_clustered()`、`args.has_flag("json")`、`is_session_valid(&viewer).await?`、`uploads.accepts(token, viewer)` | `draining()`、`args.flag("json")`、返回 `Result<bool>` 的 `validate_order`、不改状态的 `verify(token) -> bool` | 与 Rust API Guidelines 一致 |
| 转换前缀：`as_x` 有 self receiver 并返回借用视图（`as_str` 返回 `&str`，`as_bytes` 返回 `&[u8]`），`to_x` 做计算或复制，`into_x` 消耗 self | `status.as_str()`、`topic.as_bytes()` | 自由函数 `as_tenant(tenant, fut)` | 与 std 的读法一致 |
| `within` 只表示「在调用方给的事务或作用域里执行」：builder 写 `.within(&txn)`，方法写 `<verb>_within(&txn, ..)`，作用域执行器写 `within_<scope>(.., future)`；数量上限写 `_capped` | `submit.within(&txn)`、`SqlTaskStore::admit_within(&txn, ..)`、`within_actor(actor, fut)`、`payload_bytes_capped` | `body_bytes_within(value, limit)` | `within` 只剩事务与作用域一种含义 |
| `_in` 只表示「在参数给出的已有上下文里求值」，上下文可以是任一参数：渲染或事件上下文（`Validator::run_in(ctx)`、`Drawer::open_in(ctx, key)`）、租户来源（SeaORM 的 `insert_in(tenant, db, model)`）或取值范围（`validate_in(parsed, range, ..)`）；第一个参数是调用方连接或事务时写 `_within`。（机械：生产代码里 `_in` 函数的第一个参数不叫 `connection`、`conn`、`db`、`transaction`、`txn`，类型也不含 `Transaction`；参数是不是上下文靠审查） | `Validator::run_in(ctx)`、`insert_in(&tenant, db, model)`、`validate_in(parsed, range, text)` | 在调用方事务里写入的 `save_in(&txn, model)`、`save_in(db, model)` | 看到 `_in` 就知道参数是上下文，不会以为在调用方事务里写入 |
| 回到原页面的查询参数、表单字段与访问器写 `return_to`；session 内部键不受限 | `?return_to=/orders`、`TopbarCtx::return_to()`、`local_return_path(return_to)` | `?next=`、`redirect_to`、`back` | 登录、账户页与顶栏用同一个词，读者按名字就能串起整条回跳 |
| 取界面文案的方法只收 `&impl PageLanguage`：render、mount、事件与 query 里写 `&ctx`（事件里的 `ctx` 是 `&mut EventCtx`，不写 `&*ctx`），schema 闭包里写 `ctx`，ctx 之外传 `Language`。只有同一个类型已有不带语言、固定取英文的同名方法时才另写带语言的变体：动作写 `<动词>_localized`（`run_localized`、`validate_localized`），取值 getter 写 `localized_<名词>`（`label` 与 `localized_label`、`plural_label` 与 `localized_plural_label`、`message` 与 `localized_message`）；没有英文同名方法的取文案方法直接收 page，不加 `localized`（`ResourceContract::record_label(record, page)`、`Builtin::text(page, key)`）。runtime 的 `mount_localized` 与 `remount_localized` 收宿主协商出的 `Locale`，因为这时 page 还没有语言载体 | `Builtin::text(page, key)`、`Validator::run_localized(.., page)`、`ResourceError::validate_localized(.., page)`、`ResourceContract::localized_label(page)` | 收 `&Locale` 的取文案方法；`text_in(catalog, locale, ..)` | 页面语言只有一种载体，应用目录不会在某个入口静默丢失 |
| `catalog` 只作 getter（`runtime.catalog()`、`ctx.catalog()`、`Builtin::catalog()`）；交入目录的 setter 写 `with_catalog`，产出构建器的函数写 `catalog_builder()` | `LivecellPlugin::with_catalog(c)`、`kxed_livecell_sdui::i18n::catalog_builder()` | 返回构建器的 `i18n::catalog()`；setter `catalog(c)` | 读到裸 `catalog` 就是取值，不会是安装或构建 |
| `x_for(target)` 是指向某个目标的变体，`x_for(Duration)` 是限时变体（同 Laravel `pauseFor`），截止时刻写 `x_by(Instant)`；不带期限的 `x()` 用缺省上限。只有本身就是「等到某个条件」的 `wait_<条件>` 与 `join_<对象>` 直接收 `Duration`，因为它们没有无期限的同名操作。（机械：不声明 `_with_timeout` 函数，`_for` 函数的第一个参数不是 `Instant`；`_by` 的参数靠审查） | `TaskService::pause_queue_for(name, duration)`、`TaskService::drain_for(timeout)`、`PresenceRuntime::shutdown_for(timeout)`、`SyncRelay::drain_for(timeout)`、`shutdown_by(deadline)`；`ResidentService::wait_drained(budget)` | 接收 `Instant` 的 `drain_for(instant)`；`drain_with_timeout(Duration)`；收 `Duration` 的裸名 `drain(timeout)` 与收 `Instant` 的裸名 `shutdown(deadline)` | 防止 `Instant` 混进 `_for`，限时变体只有一种写法 |
| 后缀 `_with` 表示操作多收一份输入，分两种：有同名裸操作时，多收的是插值参数，或把值换成产出它的闭包与构造函数，裸名取缺省输入或只收静态值；没有裸名时，多收的是一个回调，组件靠它回答自己答不了的判定或取数，例如远程数据源的存在性判定、懒加载树的路径校验、当前页之外已选条目的展示信息。后缀 `_using` 只用于没有同名裸操作、整个显示值由闭包算出的 SDUI 声明，照抄 Filament 的 `formatStateUsing`；有裸名 `x` 时闭包变体写 `x_with`；同一属性在不同组件上签名相同时用同一个名字。参数是 `impl IntoClosure<T>` 时静态值与闭包走同一个入口，按值的含义取裸名；`TenantSwitcher::url_using` 收专用的 `Fn(&TenantChoice)`、不收静态值，所以不与收 `IntoClosure` 的 `url` 同名。前缀 `with_` 只用于 setter，`&self` 上的包装与转换写动词（`wrap_`、`append_`），消耗 `self` 的 setter 不用这两个前缀。后缀 `_detailed` 只用于错误构造器多收一段诊断文本，已有错误值上追加字段写 setter `with_detail`。（机械：同一个 impl 里不同时有返回 `Self` 的公开 `x(self, ..)` 与 `x_using(self, ..)`；`&self` 上的公开 `with_x` 返回 `Self`；没有裸名的 `_with` 是回调还是显示值靠审查） | 有裸名的 `t` 与 `t_with(key, args)`、`Catalog::message_with`、`Builtin::label_with`、`Select::options` 与 `options_with(\|ctx\| ..)`、`summarize()` 与 `summarize_with(\|ctx\| ..)`、`App::provide_with(build)`；收回调的 `Transfer::contains_with(check)`、`Transfer::selected_items_with(items)`、`Cascader::validate_path_with(check)`；由闭包算出显示值的 `format_state_using`、`dehydrate_state_using`、`TenantSwitcher::url_using`；`DateColumn::datetime(..)` 与 `TimelineItem::datetime(..)` 同名；`AuthError::unavailable_detailed(cause, detail)` 与 `AppErr::with_detail(key, value)` | 带参数的取文案写 `t_args`；收闭包的变体写 `options_fn`；已有裸名 `x` 的闭包变体写 `x_using(..)`；算显示值的闭包声明写 `format_state_with`；同一含义、同一参数类型在两个组件上取两个名字；错误构造器写 `unavailable_with_detail` | `_with` 只有「多收一份输入」一种读法：有裸名时去找它，没有裸名时多收的是组件回调；`_using` 只说明显示值整个由闭包算出，两者不混用 |
| 不做校验、把调用方给的值当作可信的构造器以 `_unchecked` 结尾，同 std 的 `from_utf8_unchecked`，rustdoc 首句写明不校验与允许的调用方；先做格式校验、返回 Result 的构造器不加。（机械：生产代码里名字含 `trusted`、没有 receiver、返回 `Self` 的 `pub fn` 以 `_unchecked` 结尾；名字不含 `trusted` 的同类构造器靠审查） | `FlyActor::trusted_unchecked(id)`；返回 `Result` 的 `TenantId::trusted(value)?` | 不校验 id 的构造器只叫 `trusted(id)`，读起来像经过了 `actor_of` 的校验 | 审查时按 `_unchecked` 一次搜出所有绕过校验的入口，handler 里出现它就是问题 |
| 带参数的失败构造器写成返回 Result 的 `new` 或 `with_x`；`try_x` 只用于同一类型已有不会失败的同名 `x`，或非阻塞的尝试获取 | `RateQuota::per` 与 `try_per`；`LivecellRuntime::with_limits(l)?` 与 `LivecellPlugin::with_limits(l)?` | 没有 `new` 却有 `try_new` 的类型；只写裸名 `limits(l)?` 的失败构造器 | 与 std `try_` 的惯例一致 |
| Builder setter：fluent DSL（App、`ConfigLoader`、查询条件、SDUI 与 Fly 组件、submit 与 emit 选项）用裸名；plugin、service（含监听声明 `TcpService`、`UdpService` 与 `SeaOrmAccountService`）、存储（`SeaOrmStore` 与它派生的 `HasMany`、`ManyToMany`）、认证 guard 声明 `AuthGuard` 与成员守卫 `ManagerGuard`、engine、options 与值类型消耗 `self` 的配置项写 `with_x`，返回 `Result<Self, _>` 的失败 setter 也一样；收 `&self`、经内部可变性换掉已装组件的安装器写 `set_x`；同一 crate 里并列类型的同一配置项同名。SDUI 与 Fly 里的分界：组件，以及交给组件渲染的子项、选项与声明（`SelectOption`、`TenantSubmit`、`NavigationItem`、`TableCapabilities`）属于 fluent DSL，用裸名；表示一次查询或一页数据的值（`TableQuery`、`PaginationState`、`RecordPage`）与展示副本（`TenantChoice`）替换其中一个数据字段时写 `with_<字段>`，同一个值上的行为声明仍用裸名（`TableState::declare`、`PaginationState::disable`）；组件上的无参显示开关写 `with_x()` 与 `without_x()`，见表后[组件开关](#组件开关)。（机械：同一个 impl 里不同时有返回 `Self` 或 `Result<Self, _>` 的公开 `x(self, ..)` 与 `with_x(self, ..)`；`*Plugin`、`*Options`、`*Service`、`*Store` 与 `*Guard` 的 inherent impl 里返回 `Self` 或 `Result<Self, _>` 的公开 `x(self, ..)` 以 `with_` 或 `without_` 开头，登记业务组件的动词见例外表；`HasMany`、`ManyToMany` 不带这五种后缀，靠审查） | `TextInput::make("t").label(..)`、`SelectOption::new(..).description(..)`、`TenantSubmit::new(..).csrf_field(..)`、`ConfigLoader::new().root(..)`；`ElasticsearchOptions::with_index_prefix`、`TcpService::with_codec(f)`、`TcpService::with_bind_addr(addr)`、`SeaOrmStore::with_audit(a)?`、`ManagerGuard::with_actor(actor, roles)`、`Layout::with_styles`、`TableQuery::with_page(2)`；`LivecellRuntime::set_upload_handler`、`set_recovery_enabled` | 同一 options 同时有 `prefix` 与 `with_prefix`；选项类型写 `SelectOption::with_description`；读起来像 getter 的安装器 `runtime.upload_handler(h)`；监听声明上与 `Tcp::bind(uid)` 撞名的裸名地址 setter `bind(addr)` | 两种写法各有适用范围，`set_` 说明调用会改动共享的运行期对象 |
| SDUI 与 Fly 组件的 `size`、`color` 这类外观 setter 与全部 `*_if` 条件 setter 收 `impl IntoClosure<T>`，同一组件里签名一致；传值的写法照常编译，按行数据取档时传闭包。禁用开关的词形是形容词 `disabled()` 加 `disabled_if(..)`，只禁用一部分写 `disabled_<部分>_if`；开关只有两种形状，见表后[组件开关](#组件开关) | `Tag::make(..).color(..).size(\|ctx: &ClosureCtx\| ..)`、`Button::make(..).size(Size::Sm)`；`RangePicker::disabled_start_if(..)`、`Textarea::without_grammarly()`；`Action::hidden()` 与 `hidden_if(..)` 同字段一致，`TextColumn::hidden_if(..)` 与 `NavigationItem::hidden_if(..)` 同形；默认开启的 `Select::without_option_label_wrap()`、`Drawer::without_close_on_escape_if(..)`、`ChartWidget::without_legend()`、`MarkdownEditor::without_preview_if(..)` | `Tag::color` 收闭包而 `Tag::size` 只收 `Size`；动词词形 `disable_start_if`、`disable_grammarly`；字段写 `hidden_if(c)`、Action 却写收闭包的 `hidden(c)`；默认已开的 `x()` 加 `x_if(false)` 才能关掉；默认开启的开关收 `bool` 写成 `legend(false)`；同一组件上 `preview_if(c)` 与 `without_preview()` 正负混用；无参开关 `hide_info()` 与 `show_total()` | 表格单元格里按行决定外观时，各组件用同一种写法 |
| SDUI 与 Fly 的构造器：实现 `SchemaComponent`、`LiveComponent` 或 `Widget`，或自带公开 `render` 的渲染组件用 `make`（同 Filament）；值类型、选项与子项、状态和声明树用 `new` | `TextInput::make`、`Dashboard::make`、`Widgets::make`、`Breadcrumb::make`；`SelectOption::new`、`TableState::new`、`Navigation::new` | 同一 crate 里一个渲染组件叫 `make`、另一个叫 `new` | 看类型是不是渲染组件就知道构造器叫什么 |
| 时长参数收 `std::time::Duration`，不收毫秒整数，也不另造时长类型；wire 与 HTML 属性要整数毫秒时在渲染处换算 | `debounce(Duration::from_millis(300))`、`Notification::duration(Duration::from_secs(8))` | `close_delay(milliseconds: u16)`、`search_debounce(milliseconds: u64)` | 同一页里的延时、防抖与存活时长只有一种写法 |
| Livecell `store::rendered` 的登记函数用描述渲染状态的形容词或名词，不用动词：`show`、`declare`、`copyable`、`options`、`locked`；SDUI 的包装写 `register_<同一个词>`。`lock`、`try_lock` 与 `*Lock` 只指互斥锁 | `rendered::locked(path)` 与 `register_locked(ctx, name)` | 只读渲染的登记函数叫 `lock`，和 `Cache::try_lock` 同词不同义 | 读到 `lock` 就知道是互斥，读到 `locked` 就知道是渲染状态 |
| 删除与读取动词按语义选：`delete` 删持久记录，`remove` 从集合或关系中移除，`clear` 清空，`reset` 恢复初始状态，`revoke` 只用于认证记录，`invalidate` 只用于缓存条目，校验错误写 `add_error`；读取用 `get`、`find`、`lookup`、`load`。包装上游库的 handle 沿用上游动词 | `event.add_error("email", "已被占用")`；`cache.invalidate(key)` | 用 `invalidate` 给表单字段加错误 | 一个动词在全仓只对应一种副作用 |

取界面文案的规则里，ctx 之外的 `Language` 有五个来源：`MountCtx::language()`、`LivecellRuntime::language(locale)` 与 handler 参数 `RequestLanguage` 带应用目录，`Language::from(locale)` 与 `Language::parse(tag)` 不带目录；`Language::new(locale, catalog)` 是这些来源共用的构造器，由宿主与测试直接给出目录。带语言的构造器写 `new_localized`（`NotificationRenderer::new_localized`、core 的 `ValidationRejection::new_localized`），带语言的动作写 `<动词>_localized`；本地化字段错误因此在 core 是构造器 `ValidationRejection::new_localized(ctx, headers, violations)`，在 Fly 是动作 `ResourceError::validate_localized(validator, data, viewer, language)`；把 page 语言装进另一个 ctx 的 setter 写 `with_page_language`（`ClosureCtx::with_page_language`），裸 `localized` 不作方法名（机械：函数名就是 `localized`）。取文案分三层，每层一组动词：

| 层 | 名字 | 查哪里 |
| --- | --- | --- |
| 目录 | `kxed-i18n` 的 `I18n::t`、`Catalog::message` | 按给定的 `Locale` 查一份目录，不属于页面语言 |
| 应用文案 | Livecell 的 `ctx.t`、`ClosureCtx::t`、`Text::resolve(page)` 与底层的自由函数 `app_text`；handler 参数的 `RequestLanguage::t` | 只查应用目录，沿目录的回退链，查不到时是 key |
| 组件库内置文案 | `Builtin::text(page, key)`、`BuiltinMessage::text(page)`、按 page 延迟解析的 `Builtin::label(key)` 与底层的自由函数 `builtin_text` | 先查应用目录里 page locale 这一种语言的同名 key，再查内置目录 |

`t` 与 `text` 是取一条文案的动词，`resolve` 只用于把已经声明好的文案值（`Text`、`NoticeCopy`）落到一种语言，`label` 只用于组件标签：SDUI 组件收 render 时才解析的 `impl IntoClosure<String>`，Fly 页面收声明期给出、按页面语言解析的 `impl Into<Text>`（`Text` 实现了 `IntoClosure<String>`，两处都能传），`TenantRole::label` 这类 `const fn` 收具体类型 `Text`，因为 `const` 里调不了 `Into::into`；带插值参数的同名变体写 `<动词>_with`，见下一条。
### 组件开关

SDUI 与 Fly 组件收 `IntoClosure<bool>` 的开关只有两种形状，同一个词在各组件上取同一种：打开一项默认关闭的行为写 `x()` 加 `x_if(..)`，关掉一项默认行为写 `without_x()` 加 `without_x_if(..)`。默认开启的开关不写无参 `x()`（调用不起作用），也不收裸 `bool`。无参开关按打开的是什么分三种词形：

- 给组件加一块默认不出现的可见部件，写 `with_<名词>()`，沿用 Mantine `withX`：`Pagination::with_edges`、`Pagination::with_total_count`、`Tree::with_lines`、`Indicator::with_zero`、`Skeleton::with_avatar`、`Slider::with_pips`、`CodeEditor::with_line_numbers`、`Table::with_density_select`。部件名不与同一类型上值类型的 `with_<字段>(value)` 撞名，`PaginationState::with_total(95)` 写总数，组件上的显示开关因此叫 `with_total_count()`。
- 打开一种能力，照抄 Filament 的 -able 形容词，保留裸名：`copyable`、`clearable`、`revealable`、`searchable`、`hoverable`。能力附带一个按钮（复制、清空、显示密码）时仍是能力，不写成 `with_copy_button()`。
- 把组件切换成另一种形态或模式，用形容词或模式名：`Pagination::simple()`、`Pagination::hidden_on_single_page()`、`Tabs::card()`、`TextColumn::badge()`、`FileUpload::avatar()`、`DatePicker::calendar()`。

`show_`、`hide_` 不作开关前缀。

由闭包算出的状态值（`visible`、`authorize`、`checked`、`loading`、`has_more`、`stale`、`expanded`、`open`、`spinning`、`saved`）直接收闭包，同 Filament 的 `visible(Closure)`；有收闭包的 `visible` 的组件同时有写同一字段的 `hidden()` 加 `hidden_if(..)`。值类型替换一个数据字段的 `with_<字段>(bool)`（`RecordPage::with_more`、`TenantChoice::with_current`、engine 的 `ViewerTenant::with_current`）照收 `bool`；不带渲染 ctx 的纯数据节点 `TreeNode::disabled_if` 收 `bool`，见例外表。engine 的类型化 HTML builder（`HtmlAttributes::hidden(bool)`、各元素的 `autofocus(bool)`）照抄 HTML 布尔属性名，不按开关规则改写。

字段的 `required()` 加 `required_if(c)` 也是这种形状；按另一字段取值判定必填的校验规则写 `Rule::required_if_equals(other, value)` 与 `Rule::required_unless_equals(other, value)`，不与字段 setter 同名。

机械检查：第一个参数收 `IntoClosure<bool>` 的公开 setter 以 `_if` 结尾或是上述状态词，状态词清单由 docs-check 对照 `setters::STATES`；SDUI、Fly 与 engine（类型化 HTML builder 所在的 `plugins/livecell/engine/src/elements/` 除外）里第一个参数收 `bool` 的公开 setter 以 `with_` 开头或登记在例外表，无参 setter 不以 `show_`、`hide_` 开头，无参的 `with_x()` 不以 `able` 结尾，有收闭包 `visible` 的 impl 同时有 `hidden_if`。部件名词与模式名的区分靠审查。

## 4. ctx 访问器与扩展 trait

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 扩展 trait 命名为 `AppCtx` 加 PascalCase 的访问器名或域名，workspace 内不重名，放在所属 crate 的 `src/ctx.rs`，blanket impl 写 `impl<C: AsRef<AppCtx> + ?Sized>` | `AppCtxCache::cache` | `AppCtxOrderStore::order_stores` | 所有上下文都经 `AsRef<AppCtx>` 得到这些方法 |
| 句柄访问器是名词 getter，不加 `get_`，去掉 `Service`、`Runtime`、`Connection` 后缀；返回 `Result<_, AppErr>`，state 缺失时报 500 `state_not_registered`，标 `#[track_caller]`。AppState 里的共享服务返回 `Arc<T>`，现场构造的视图返回 `T` | `ctx.tasks()?`、`ctx.http()?`、`ctx.password_verifier()?` | 返回 `PasswordVerifier` 的 `ctx.hashers()` | 与 Laravel 的 `DB`、`Cache`、`Http` 用法一致 |
| 动作方法用动词，返回 builder 或 Future；按 key 定位的引用（`resident(id)`、`notifications(of)`）可以不返回 Result | `ctx.submit(t).key(k).await?` | 平铺的 `ctx.submit_delayed(..)` | 可选项都放进 builder |
| handler 取官方 plugin 的句柄只用访问器；`require_state::<T>()` 只用于应用自己 provide 的 state 与 Plugin 的三种上下文。对应用公开句柄的官方 plugin 都提供访问器，auth 与 Fly 两侧同时提供 | `ctx.fly_accounts()?`（命令与 Seeder 再取 `.admin()?`，代登录者写入取 `.admin_of(&viewer).await?`）；`ctx.redis()?`；`ctx.require_state::<Mailer>()?` | handler 里写 `ctx.require_state::<SearchClient>()?` 取官方句柄 | 用户只学一种写法 |
| 上下文上的 bool 查询以 `is_` 开头；「只看本进程」的限定词放在末尾，写 `_local`，不写副词 `_locally`（机械：函数名以 `_locally` 结尾；限定词放在开头的靠审查） | `is_cancelled()`、`is_online_local(uid)`、`topic_connection_count_local(t)`、`ResidentRef::is_owned_local()` | `local_room_count(r)`、`is_<谓词>_locally()` | 本进程变体可以按前缀补全 |
| 计数方法名里的名词写被计的对象，同一个名词在计数与列表上指同一种东西：数连接写 `connection`，数去重的 uid 写 `online` 或 `member`。（靠审查：计的是连接还是 uid 由实现决定，签名都是返回 `usize`，名字和函数体都没有能机械比对的信号；改过名的旧名登记在改名表里） | `topic_connection_count_local(t)` 数连接，`topic_members(t, limit)` 列去重 uid，`online_count_local()` 数 uid | 按连接计数的方法名里写 `member`，与列 uid 的 `topic_members` 用同一个词 | 读者按名字推断的单位与返回值一致，同一 uid 开两个标签页时不会把连接数当人数 |
| 连接与地址访问器不缩写，名字与类型名对应 | `ws.connection_id()`、`ws.client_ip()`、`udp.peer_addr()` | `udp.addr()` | 名字直接说明返回的是连接 id、客户端 IP 还是对端地址，其他上下文提供同一概念时沿用同名 |
| 同一操作在 ctx 与 service 上同名，查找方法名里带对象名；同名的方法参数形状与报错时机也相同 | `ctx.lookup_task` 与 `TaskService::lookup_task`；`lookup_cron`；`ctx.resident::<R>(id)` 与 `ResidentService::resident::<R>(id)` 都收 `impl Into<String>`，非法 id 都在调用时返回 `InvalidId` | service 上只叫 `lookup`；service 版 `resident` 收已校验的 `ResidentId` 而 ctx 版收字符串 | 从方法名推出返回类型与错误类型，两处不会各有一套前置校验 |

## 5. 配置键、环境变量与 feature

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 时长值用 humantime 文本，键名不带单位后缀；一次操作的期限叫 `*_timeout`，`deadline` 只用于绝对时刻。（机械） | `fabric.session.retire_timeout` | `orders.retry_secs`、`orders.drain_deadline` | 见 [配置参考](CONFIGURATION.md) 的时长写法 |
| 时间概念的固定词：周期间隔 `*_interval`，租约时长 `lease_duration`，存储记录到期 `ttl`，凭据有效期 `*_lifetime`，终态保留期 `*_retention`，宽限期 `*_grace`，闲置期限 `*idle_timeout`，退避 `initial_backoff` 与 `max_backoff`，尝试次数上限 `max_attempts`，建连期限 `connect_timeout`，调用后端的期限 `backend_timeout`；带前缀的 `*_ttl` 不用。公开的时长常量与限额字段用同一组词。（机械：配置键；常量与字段靠审查） | `residents.placement.lease_renew_interval`、`redis.connect_timeout`、`tasks.results.ttl`、`fly.accounts.challenge_lifetime`、`livecell.forward.connection_idle_timeout`；签名 token 的 `TOTP_SETUP_LIFETIME`、`RECENT_AUTH_LIFETIME`，`LivecellLimits::resume_idle_timeout` | `orders.sync_tick`、`orders.retry.attempts`、`orders.min_delay`、`orders.token_ttl` | 一个时间概念对应一个词 |
| 字节数键以 `_bytes` 结尾，容量组里与 `items` 成对时可以写裸 `bytes`；条数上限写 `max_<名词>` 或 `max_entries`；一批的条数沿用行业叫法 `batch_size`（`notify.batch_size`、`search.sync.batch_size`），滑动窗口的跨度写 `*_window`（`tasks.map.reorder_window`、`livecell.forward.stream_window`）；只有 h2 SETTINGS 与 Argon2 的 `*_kib` 照抄上游名，hyper builder 的非 SETTINGS 参数按本规则改写（`server.http.h2.max_send_buffer_bytes`） | `server.http.max_body_bytes`、`session.memory.max_entries` | 表示条数的 `orders.max_size` | 字节和条数不用猜 |
| 键名不缩写，`in_flight` 拆成两个词，速率写 `requests_per_<单位>`。（机械） | `max_in_flight`、`source_requests_per_second` | `orders.max_inflight`、`orders.rps` | 同一个词只有一种拼法，与指标一致 |
| 开关放在子表里叫 `enabled`，`auto`、`true`、`false` 三态也叫 `enabled`；放宽限制用 `allow_*`，强制要求用 `require_*`，不写否定式。（机械：否定式） | `server.http.h2.enabled` | `orders.mode = "auto"`、`orders.disable_audit` | 同一类型只用一个键名 |
| 密钥轮换：当前值叫 `key` 或 `secret`，旧值叫 `previous_<同名复数>`，`previous_` 放在开头；编码方式不写进键名，值按 `app.key` 的规则解码。（机械） | `fly.accounts.previous_totp_keys` | `orders.signing_previous_keys`、`orders.key_hex` | 轮换时按同一模式找旧值 |
| 同一层不同时出现标量 `<x>_id` 与子表 `<x>`；兄弟键共用前缀。（机械：前一项） | `fabric.cluster.id`；`health_checks.interval` 与 `health_checks.timeout` | `orders.shop_id` 与 `orders.shop.region` 并存 | 同一个对象的属性放在同一张表里，按前缀能找全一组键 |
| 配置键只经 `KXED__<NS>__<PATH>` 设置；单下划线的 `KXED_<NAME>` 只用于加载器选择器（`KXED_ENV`、`KXED_CONFIG_DIR`）、进程引导（`KXED_LOG_FORMAT`、`KXED_BUILD_REVISION`、解开加密配置文件的 `KXED_CREDENTIALS_KEY`）、镜像构建参数（Dockerfile 的 `ARG KXED_REVISION` 与 `ARG KXED_VERSION`；builder 阶段把 `KXED_REVISION` 转成编译期的 `KXED_BUILD_REVISION`，所以 `docker build` 传 `--build-arg KXED_REVISION`，在镜像外直接 `cargo build` 时（如 EC2）才设 `KXED_BUILD_REVISION`）、测试变量（`KXED_TEST_*`）、仓库工具变量（`KXED_<xtask 命令或步骤>_*`，如 `KXED_SERVICES_REGISTRY`、`KXED_SMOKE_PORT_BASE`、`KXED_UPGRADE_MIX_BASE`、`KXED_DEPLOY_DOCKER`、`KXED_DB_OUTAGE_NETFILTER_IMAGE`、`KXED_FUZZ_SEED_DIR`）与宿主专属项（端口、IP、镜像，名字里带 `PORT`、`IP`、`SUBNET` 或 `IMAGE` 段）。compose 里与配置键一一对应的宿主变量直接用键的变量名；部署、示例与测试文档代码块里的 shell 局部值不带 `KXED_` 前缀（`REDIS_URL`），手工给脚本的测试输入写 `KXED_TEST_*`。代理与 systemd 读的值同样不带 `KXED_` 前缀（`CADDY_SITE_ADDRESS`）。（机械：compose 与 `deploy/`、`examples/`、`tests/` 下 Markdown 代码块里读取或赋值的单下划线变量，以及 `.env` 环境文件与 Caddyfile 里的单下划线变量） | `KXED__APP__KEY: ${KXED__APP__KEY:-}` | `KXED__ORDERS__TOKEN: ${KXED_ORDERS_TOKEN:-}` | 只差一个下划线的变量被加载器静默忽略 |
| 用户自定义的映射键（队列、具名连接、webhook 来源、监听名）只用 `[a-z0-9_]`，长度 1 到 64，由各 section 的 check 函数在预检与启动时校验 | `tasks.queues.<name>` 取 `reports` | 名字取 `Reports-v2` | 环境变量里 `-` 无法 export，`.` 是层级分隔符 |
| 仓库测试变量写 `KXED_TEST_<域或工具>_*`，测试进程交给自己子进程的变量写 `KXED_TEST_<域或工具>_CHILD_*`；基准变量写 `KXED_BENCH_<工具或域>_*`，`benchmark/` 下读写的单下划线变量都是基准变量，同一个二进制的变量共用一个前缀；裸整数时长的单位后缀只用 `_SECS` 或 `_MS`。（机械：`crates/`、`capabilities/`、`plugins/`、`examples/` 与 `tests/` 的测试代码（含 shell 脚本与 `e2e/` 下经 `process.env.` 读的浏览器用例）读写的单下划线变量以 `KXED_TEST_` 开头，引导变量、仓库工具变量与宿主专属项除外；`<域或工具>` 段与 `_CHILD_` 段靠审查） | `KXED_TEST_SEAORM_DATABASE_URL`、`KXED_TEST_SEAORM_KEEP_DATABASE`、`KXED_TEST_NETFILTER_IMAGE`、`KXED_TEST_AUTH_CHILD_TOKEN`、`KXED_BENCH_TASK_NODES`、`KXED_BENCH_SURFACES_JOB` | `KXED_ORDERS_TEST_URL`、子进程变量 `KXED_AUTH_CHILD_TOKEN`、`KXED_LOADGEN_N`、`KXED_TEST_ORDERS_WAIT_SECONDS` | gate 按 `KXED_TEST_` 前缀清除变量，顺序写反就清不到；基准变量按前缀就能与应用变量分开 |

后端名有两个命名空间：CLI 参数值用 `pg`、`mysql`、`tidb`、`redis`、`valkey`、`sqlite`（`services rounds --sql pg`）；feature 名与测试用例前缀用 `postgres`（feature `storage-postgres`、用例 `postgres_released_connection_..`）。

## 6. 错误码

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 错误码只用 `[a-z0-9_]`，格式为 `<域>_<情形>`，前缀取下面「域词」一行里产生它的那个域；不带域前缀的只有无效输入 `invalid_<物>`（`invalid_json`、`invalid_page`、`invalid_credentials`、`invalid_two_factor`）与下面三张白名单。（机械） | `task_not_found`、`http_client_timeout`、`unauthorized` | `payment_rejected` 出自 http-client，`credentials_conflict` 缺域 | 调用方按 code 分支处理，前缀说明错误来源 |
| 情形词放在末尾，从「情形词」一行选；无效输入写 `[<域>_]invalid_<物>`，对象就是域本身时写 `<域>_invalid`；没有可用对象写 `<域>_no_<物>`；对象无法完成某个动作写 `<域>_<物>_un<动词>able`。（机械） | `state_not_registered`、`invalid_username`、`task_no_executor`、`task_unreadable` | `payment_error`、`coupon_differs`、`job_panicked`、`queue_full` | 看 code 的末尾就能判断类别 |
| `violations` 数组里的字段规则 code、SDUI 文案键、Livecell 回执里的 `error.code` 与 WebSocket close frame 的原因（`unauthorized`、`policy_violation`，取 RFC 6455 close code 1008 的名字）是另外的命名空间 | `file_type`、`page_gone`、`policy_violation` | 把 SDUI 文案键当成 AppErr code 检查 | 机械检查只看 `with_code` 的实参与 `code()`、`*_code()` 函数体，其中的 `&str` 常量先按本文件、再按全部生产源文件解析 |

域词：`auth`、`authentication`、`authorization`、`cache`、`channel`、`command`、`component`、`cookies`、`csrf`、`database`、`dispatch`、`event`、`feature`、`fly`、`http`、`http_client`、`inspect`、`livecell`、`maintenance`、`migration`、`notify`、`object_store`、`password`、`policy`、`presence`、`push`、`rate_limit`、`redis`、`resident`、`search`、`seeder`、`session`、`settings`、`signature`、`task`、`tenant`、`topic`、`totp`、`webhook`。

一个 crate 可以有几个域词：auth 产生 `auth_`、`password_`、`totp_`，core 产生 `authentication_`、`authorization_`、`channel_`、`cookies_`、`database_`、`event_`、`http_`、`policy_`、`push_`、`signature_`、`task_`、`tenant_`、`topic_`、`webhook_`，facade `kxed` 产生 `command_`、`dispatch_`、`event_`、`http_`、`resident_`、`task_`、`topic_`，Livecell host adapter `kxed-plugin-livecell` 产生 `livecell_`、`fly_`、`component_`、`authentication_`、`csrf_`、`notify_`，seaorm 产生 `database_`、`migration_`、`seeder_`，session 产生 `session_`、`csrf_`，security 产生 `rate_limit_` 与请求层拒绝的 `http_`（`http_host_denied`、`http_https_required`）；只产生一个域词的 crate 不列。多个域词都匹配时取最长的一个，`http_client_timeout` 的域是 `http_client`。

情形词：`_unavailable`、`_not_found`、`_not_registered`、`_not_declared`、`_missing`、`_required`、`_taken`、`_mismatch`、`_too_large`、`_too_long`、`_too_short`、`_exceeded`、`_exhausted`、`_timeout`、`_conflict`、`_violation`、`_failed`、`_panic`、`_internal`、`_busy`、`_rate_limited`、`_closed`、`_cancelled`、`_interrupted`、`_superseded`、`_expired`、`_lost`、`_denied`、`_forbidden`、`_rejected`、`_unsupported`、`_unconfirmed`、`_indeterminate`、`_unknown`、`_not_executed`、`_partially_admitted`、`_settled`、`_business`。

| 情形词 | 用于 |
| --- | --- |
| `_unavailable` | 依赖、存储或运行期资源暂时不可用：HTTP 503，命令退出 69，稍后重试可能成功；应用接线缺少能力是 500，写 `_not_registered` 或 `_unsupported`，接线两端对不上写 `_mismatch` |
| `_mismatch` | 两份应当一致的值不一致：接线或配置对不上（`account_transaction_database_mismatch`、`fly_account_service_mismatch`，500 `AppErr::wiring`），请求带来的值与服务端保存的不一致（`csrf_token_mismatch`、`tenant_mismatch`，403），存储里的值类型与这次操作不符（`cache_type_mismatch`，409）。请求与已有记录冲突的业务结果写 `_conflict`（`fly_role_conflict`、`fly_tenant_name_conflict`） |
| `_not_registered`、`_not_declared` | 装配时缺注册；`_not_declared` 专指本 binary 没有声明这种 Resident 类型，与滚动升级期远端不认识的 `resident_not_registered` 分开 |
| `_missing`、`_required` | `_missing` 只用于缺配置值或缺请求输入；`_required` 是缺前置步骤或前置条件，如 `auth_password_confirmation_required`、`tenant_required` |
| `_exceeded`、`_exhausted` | `_exceeded` 是单次请求超过上限；`_exhausted` 是共享预算或重试次数用尽，如 `task_retry_exhausted` |
| `_conflict`、`_violation` | `_conflict` 是与当前状态冲突（409）；`_violation` 只用于数据库约束，取 PostgreSQL 的条件名 `unique_violation`、`foreign_key_violation` |
| `_busy`、`_rate_limited` | 容量或并发占满、对方限流，确定未执行，稍后重发可能成功 |
| `_closed`、`_cancelled`、`_interrupted`、`_superseded`、`_expired`、`_lost` | 对象已关闭或正在 drain、调用方取消、进程退出打断、被新的持有者取代、保留期已过、连接或归属丢失 |
| `_denied`、`_forbidden`、`_rejected`、`_unsupported` | 规则判定不放行、禁止的用法或来源、对方拒绝、不支持这种用法（含应用换上的实现不提供这项能力，如 500 `fly_admin_unsupported`） |
| `_unconfirmed`、`_indeterminate`、`_unknown`、`_not_executed`、`_partially_admitted` | 已发出但没有确认、结局无法判定、提交结局未知、确定没有执行、多个接收方只有一部分接纳 |
| `_settled`、`_business` | 结局已定的失败、业务错误原样透传，类别看业务自己的 code |

HTTP 通用白名单：`not_found`、`unauthorized`、`forbidden`、`conflict`、`rate_limited`、`validation_failed`、`unsupported_media_type`、`not_acceptable`、`file_too_large`、`too_many_fields`、`busy`、`source_busy`、`maintenance`、`closed`、`peer_dead`、`no_route`、`too_large`、`encode_failed`、`app_error`、`random_unavailable`、`request_context_unavailable`、`state_not_registered`、`app_key_missing`、`encrypt_failed`、`decrypt_failed`、`tenant_mismatch`。

`source_busy` 与 `busy` 是同一对接入结论，WebSocket、SSE 与流式 gRPC 共用，也是 `kxed_connection_admission_reject_total` 的 `reason` 标签值，不属于某一种协议；`maintenance` 是维护模式下全部路由的 503，与 `busy` 一样不属于某个域。

账户白名单（auth 与 Fly 共用）：`username_taken`、`password_too_short`、`account_referenced`、`account_transaction_database_mismatch`。

不带域前缀的无效输入码按 `invalid_<物>` 放行，不进白名单：HTTP 的 `invalid_json`、`invalid_form`、`invalid_query`、`invalid_path`、`invalid_request_path`、`invalid_body`、`invalid_multipart`、`invalid_page`，账户的 `invalid_credentials`、`invalid_username`、`invalid_password`、`invalid_login_challenge`、`invalid_two_factor`，请求身份的 `invalid_identity`，审计的 `invalid_actor`；对象属于某个域时写 `<域>_invalid_<物>`（`tenant_invalid_route`），对象就是域本身时写 `<域>_invalid`（`signature_invalid`）。`invalid_` 之后以域词开头的码由机械检查拒绝，账户表单字段 `invalid_password` 除外。

命令白名单：`usage`、`config`、`unavailable`、`error`、`interrupted`、`cancelled`、`panic`。

命令白名单是编译出的应用命令 `--json` 错误按退出类别给出的 code，见 [SPEC 的命令退出码](SPEC.md#命令的两档与退出码)；业务自带 code 时用业务的 code。

Livecell 的 WebSocket 回执与 HTTP 命令响应里的 `error.code`（`page_gone`、`revision_conflict`、`busy`、`unauthorized`、`finalization_error`）是浏览器 runtime 按字面量分支的 wire 合同，由 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)约束，跟随 browser runtime 一起改，不按本节的域前缀规则改名。

上游返回 HTTP 5xx 时 http-client 的 code 是 `http_client_server_error`，`server_error` 是 HTTP 的行业叫法，不算本域失败。

## 7. 指标、告警、日志与 span

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 指标名是 `kxed_<域>_<主语>[_<事件>]_<单位>`，主语用单数：计数器以 `_total` 结尾，时长用 `_seconds`（直方图）或 `_seconds_total`（累加值），字节用 `_bytes`，时刻用 `_timestamp_seconds`，上限用 `_limit`。gauge 只有三种写法：已接纳、尚未结束、占着准入名额的请求、操作、handler 与长连接写 `<主语>_in_flight`；当前持有的对象数（会话、page、实例、绑定、待处理行）以名词复数结尾，与 `<主语>_limit` 成对时也是复数；形容词或分词结尾只表示 1/0 状态。对象计数的 `_total` 计数器见下一行。（机械：`inflight`，`_in_flight` 与 `_limit` 前的复数主语，以 `active`、`open`、`required` 或 `ed`、`ing` 结尾的词收尾的 gauge（`metric_names.rs` 的 `SWITCHES` 登记的 1/0 gauge 除外），以及写成 `_max_<名词>` 的上限（`_max_seconds` 这类观测最大值除外）） | `kxed_http_request_in_flight` 与 `kxed_http_request_limit`、`kxed_connection_in_flight` 与 `kxed_connection_limit`；`kxed_resident_instances` 与 `kxed_resident_instance_limit`、`kxed_udp_bindings`、`kxed_fabric_sessions`、`kxed_task_running_items`、`kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size`、`kxed_database_pool_connection_limit`；`kxed_plugin_ready`、`kxed_cache_degraded` | `<主语>s_in_flight`、`<主语>_inflight`、`<主语>s_limit`、表示实例数的 `<主语>_active`、表示连接数的 `<主语>_registered`、表示成员数的 `<主语>_agreeing` 与 `<主语>_required`、表示连接上限的 `<主语>_max_connections` | 与 Prometheus 约定一致（node_exporter 的 `nf_conntrack_entries` 与 `nf_conntrack_entries_limit`），配置键也写 `in_flight`；1/0 开关与计数读法不同，告警不会把计数当开关比较 |
| `/stat` 快照与 `*MetricsSnapshot` 里与某个 gauge 或计数器读同一个值的字段，用该指标名去掉 `kxed_<域>_` 前缀后的词，所在段已经说明的主语可以省去：读整个计数器的字段保留 `_total`；按一个标签取单项的字段是去掉 `_total` 的指标词后接标签值，不带 `_total`；按标签全量输出时写以标签值为键的 `<主语>_by_<标签>` 映射；`_seconds_total` 计数器在快照里的整数累计值写 `<主语>_nanos_total`，全仓只用纳秒一种单位；指标改名时这些字段在同一提交改名（字段靠审查；读同一个值的 getter 不论是否按标签取单项都以 `_total` 结尾，见下一行的机械检查）。`stat --remote` 的汇总列与 `--json` 的 `total` 键把节点快照的段名与字段名连写成 `<段>_<字段>`，presence 段的字段以 `online_` 开头、已说明主语，不加段名；标识节点的列 `node`、`pid`、`version`、`uptime_secs` 不按这条，`total` 另有 `node_count`、`reachable` 与 `versions`（机械） | `EventMetricsSnapshot::handler_nanos_total`、`LivecellMetricsSnapshot::upload_handler_nanos_total` 与 `ResidentMetricsSnapshot::tick_nanos_total` 对应 `kxed_event_handler_seconds_total`、`kxed_livecell_upload_handler_seconds_total` 与 `kxed_resident_tick_seconds_total`；`resident.instances` 与 `resident.instance_limit` 对应 `kxed_resident_instances` 与 `kxed_resident_instance_limit`，`connections.in_flight` 对应 `kxed_connection_in_flight`，`PlacementMetricsSnapshot::quorum_size` 对应 `kxed_placement_quorum_size`；`EventMetricsSnapshot::durable_skip_total` 对应 `kxed_event_durable_skip_total`，`LivecellMetricsSnapshot::command_busy_reject_total` 对应 `kxed_livecell_command_busy_reject_total`，`ResidentMetricsSnapshot::call_retry_total` 对应 `kxed_resident_call_retry_total`，按 `reason` 拆分的 `notify_drop_capacity` 对应 `kxed_resident_notify_drop_total{reason="capacity"}`，`http.responses_by_class` 对应 `kxed_http_responses_total{class}`，`log.line_drop_total` 对应 `kxed_log_line_drop_total`；汇总键 `connections_in_flight`、`resident_mailbox_depth` 对应节点快照的 `connections.in_flight` 与 resident 段的 `mailbox_depth` | 汇总键把 `resident.mailbox_depth` 缩写成 `mailbox`，或只写字段名 `live_nodes`；指标已是 `kxed_resident_instances` 时快照字段仍叫 `active`；指标已是 `kxed_placement_quorum_size` 时字段仍以 `_required` 结尾；计数器已是 `<主语>_reject_total` 时字段仍以 `_rejected` 结尾；一个快照按纳秒、另一个按微秒（`_micros_total`）累计 | 写脚本的人按字段名到 Prometheus 里找同一个值，旧词还会被读成 1/0 开关，同一快照里也不会有 `_reject_total` 与 `_rejected` 两种写法 |
| 读一个计数器的公开 getter（`*Metrics`、内置 store、连接表与日志 guard 上）与快照字段同形：取指标名去掉 `kxed_<域>_` 后的词，保留 `_total`；按标签读单项时标签作参数，参数名与标签名相同，按取值拆成几个方法时取值并进主语；标签参数只有两种写法：取值由 kxed 定死的标签（`operation`、`source`、`reason`、`outcome`）收公开枚举，写错的值编译不过，应用命名的 guard 收 `&str`；进程级计数写关联函数，按实例计的写 `&self` 方法。（机械：`_total` getter 的参数不收 `impl AsRef<str>`、`impl Into<String>`，四个封闭标签不收 `&str`、`String`；`impl <X>Metrics` 块里返回 `u64` 的 `pub fn`，以及任一固有 impl 里返回 `u64` 或 `usize`、只读同文件中仅经 `fetch_add` 累加的原子，或整个方法体是一个以 `<x>_total(..)` 调用收尾的表达式的 `pub fn`，以 `_total` 结尾；计数在别的文件累加、经 helper 读原子，或委托给外部 crate 计数器（如 tracing-appender 的 `ErrorCounter::dropped_lines`）的靠审查） | `LogGuard::line_drop_total()`、`SessionMetrics::evict_total()`、`MemorySessionStore::anonymous_evict_total()`、`SessionMetrics::backend_error_total(operation)`、`SessionMetrics::record_write_reject_total()`、`AuthMetrics::store_timeout_total(guard, source)`、`AuthMetrics::login_limit_saturation_total()`、`AuthMetrics::decisions_total(guard, outcome)`、`SecurityMetrics::reject_total(reason)`、`ConnMap::wire_drop_total()`、`UnavailableCause::unavailable_total()`、`PresenceTable::admission_reject_total()` | `evictions()`、`login_limit_saturation()`、`rejects(reason)`、`count(guard, outcome)`、参数名 `op` 或 `path` 对应标签 `operation` 或 `source`、写错值静默读到 0 的 `backend_error_total("lode")` 与 `store_timeout_total(guard: impl AsRef<str>, ..)` | 按指标名就能写出 getter，同一个计数在 `/metrics`、快照与 getter 里同词 |
| 结局计数器用单数的动词原形或名词，`_total` 前不写 `ed` 或 `ing` 分词：`_reject_total`、`_drop_total`、`_error_total`、`_failure_total`、`_timeout_total`、`_panic_total`、`_cancel_total`、`_evict_total`、`_retry_total`、`_abandon_total`、`_start_total`、`_ignore_total`、`_skip_total`、`_miss_total`；结局是一种状态时，状态词是分词就改用名词，如 `_exhaustion_total`、`_saturation_total`，状态词本身是形容词就原样写，如 `_unavailable_total`、`_busy_total`、`_full_total`、`_unknown_total`、`_corrupt_total`，成功写 `_ok_total`，与同一结局的错误码情形词同形，不改成名词形；对象计数用名词复数，如 `_requests_total`、`_deliveries_total`、`_records_total`，结局修饰的对象写在结局词之前（`_delivery_miss_total`）。（机械：`_total` 前以 `ed` 或 `ing` 收尾的词，以及 `metric_names.rs` 的 `OUTCOMES` 登记的旧写法与名词形；结局词前的分词修饰与其他形容词靠审查） | `<主语>_reject_total`、`<主语>_evict_total`、`<主语>_exhaustion_total`、`kxed_i18n_miss_total`、`kxed_presence_delivery_miss_total`、`kxed_auth_unavailable_total`、`kxed_fabric_tell_busy_total`、`kxed_fabric_ask_table_full_total` | `<主语>_rejected_total`、`<主语>_evicted_total`、`<主语>_errors_total`、`<主语>_exhausted_total`、`<主语>_missing_total`、`<主语>_missed_delivery_total`、`<主语>_unavailability_total`、`<主语>_fullness_total` | 同一个事件只有一种后缀 |
| 标签名从固定词表选，词表与含义见本节表后 | `{operation}`、`{outcome}`、`{state}` | `{action_kind}`、`{res}`、`{status}` | 告警表达式可以跨 family 复用 |
| 告警名是 `Kxed<域><主语><状态>`，域取表达式所用指标的域；表达式跨几个域的 panic 计数时（`KxedRuntimePanicked` 看 `kxed_event_panic_total`、`kxed_handler_panic_total` 与 `kxed_resident_deactivate_panic_total`）写执行面 `Runtime`。结尾的状态词取本节表后的词表；`increase(..) > 0` 的一次性事件以 `ed` 结尾的过去分词收尾；唯一例外是 `Watchdog`。（机械：`Kxed` 前缀、字符、结尾的状态词与 `increase(..) > 0` 的过去分词；域词靠审查） | `KxedTaskCronReconcileFailed`、`KxedHttp5xxRatioHigh` | `KxedOrdersQueueDrop`、`KxedOrdersErrors`、`KxedOrdersSkew` | 值班人员从告警名就能找到对应指标 |
| tracing 字段：错误原文用 `error`，原因枚举用 `reason`，操作名用 `operation`，序号用 `<名>_index`，Fabric 的 wire kind 用 `wire_kind`；时长写整数加 `_ms` 或 `_secs`，不用 Debug 格式。整数时长与 Unix 时刻的结构体字段、函数名、参数与局部变量同样只用 `_ms` 与 `_secs` 两种后缀，不写 `_millis`、`_seconds`；Unix 毫秒时刻写 `<名>_unix_ms`（`due_unix_ms`、`until_unix_ms`），Unix 秒写 `unix_secs`。例外：facade 的业务响应事件与 `kxed-plugin-seaorm` 的语句事件（两条供 `kxed-plugin-inspect` 读取的 TRACE）把 `elapsed_ms` 写成带小数的毫秒，亚毫秒的语句也有读数；Prometheus 指标名的 `_seconds`、随指标名的快照字段（`fence_skew_max_seconds` 对应 `kxed_placement_fence_skew_max_seconds`）与 `*_nanos_total`，以及不是整数时长的开关与校验（`with_seconds()`、`whole_seconds`）。（机械：类型里有整数的 `pub` 字段与函数返回值不以 `_millis`、`_seconds` 结尾，同文件有同名指标的快照字段除外；字段名 `detail`、`err`、`op`，含不带 `%`、`?` 的 `<字段> = <值>`（let、const、static 行除外）与简写 `%<字段>`、`?<字段>`，以及字段名或值带 `elapsed`、`timeout`、`duration`、`interval`、`deadline`、`budget`、`delay` 的 `?` 字段，以及整串只有一个 Debug 占位、实参是这类时长的 `format!` 与 `format_args!`，这种字符串只作日志字段值） | `warn!(error = %e, reason = "timeout", elapsed_ms = ..)`、`timeout_ms = limit.as_millis() as u64`、`TaskAdmission::due_unix_ms`、`storage::lease_ms(duration)`、`LoginOptions::idle_secs` | `warn!(detail = %e, op = ?op, elapsed = ?d)`；时长字段与函数同时写 `_ms`、`_millis`、`_secs`、`_seconds` 四种后缀 | JSON 日志按字段过滤，日志字段与指标标签同名 |
| 日志 target 是 tracing 缺省的模块路径：package 名把 `-` 换成 `_`，如 `kxed_task::durable::claim`、`kxed_fabric::..`、`kxed_plugin_auth::..`；只有框架入口的日志写显式 target，取值见表后 | `RUST_LOG=info,kxed_task=debug`、`RUST_LOG=info,kxed::config=debug` | 按 `kxed::task=debug` 过滤 Task 日志（没有这个 target，过滤不报错也收不到日志） | 不必在每个 crate 维护 target 常量，按 crate 名就能过滤 |
| span 名是点分小写的 `<域>.<动作>`，日志里的 tracing 名与导出的 OTel 名相同；capability 经 `kxed_core::trace::instrument(parent, name)` 建远端父 span 时，`name` 同样按这条写，facade 为每个这样的名字写一个 span 字面量，没有字面量的名字不建 span。（机械：span 宏与 `trace::instrument` 的名字字面量是点分格式；每个 `trace::instrument` 的名字在 facade 的 span 表里有一行，表里每一行都有调用方） | `task.attempt`、`http.request`、`instrument(parent, "event.handle")` | `orders_sync`、`connection`；只靠 `otel.name` 换名的占位 span `kxed.remote` | 与 OpenTelemetry 风格一致，按 tracing 名过滤日志与按 span 名查 trace 得到同一批 span |

显式日志 target：

| target | 写这个 target 的日志 |
| --- | --- |
| `kxed::access` | 业务端口的逐请求访问日志，`server.http.access_log.enabled` 控制 |
| `kxed::config` | 配置加载报告 `configuration loaded` 与 `config.strict = false` 时的逐段 warn |
| `kxed::plugin` | 启动回滚、停机收尾、命令进程的 Plugin 生命周期与 Plugin 托管任务 |
| `kxed::runtime` | 监听启动、暴露策略与 TLS 证书重载，以及 Livecell 与 Fly 按来源计数时的代理部署提示 |
| `kxed::livecell` | `plugins/livecell` 下 runtime、SDUI、Fly（含 SeaORM 数据服务与账户 service）与 host adapter 的全部日志，包括 mount、重挂、组件回收、命令超时、上传与跨节点转发；facade 在 `livecell-fly` 下为 Fly 页面实现的数据面（`crates/kxed/src/assembly/fly_queue_admin/` 的队列与死信页、`fly_notifications/` 的通知中心）读不到存储时的 warn 也写这个 target，按 Fly 过滤时一并收到；只有上面 `kxed::runtime` 那条代理部署提示与下一行的 `kxed::livecell::admin` 例外 |
| `kxed::livecell::admin` | Fly 用户管理页、成员页、handler 里的 `FlyAdmin` 与 `fly` 运维命令每次授予或改变访问的写入成功后各记一条的审计事件；属于 `kxed::livecell` 的子 target，按 `kxed::livecell` 过滤时一并收到 |
| `kxed::mailbox` | mailbox 的 ask 无路由拒绝与入站 drain 超时 |
| `kxed::webhook` | 配置了 `webhooks.<name>` 却没有登记来源的提示 |
| `kxed::stat` | `stat` 命令读不到 `server.addr_file`、改用管理端口 |
| `kxed::i18n` | Fluent 目录缺少文案键，以及文案格式化出错（少传参数、未注册函数、`NUMBER` 或 `DATETIME` 收到不接受的参数） |

标签名词表：

| 标签 | 含义 |
| --- | --- |
| `outcome` | 一次操作的结局 |
| `reason` | 拒绝、丢弃、失败或不可用的原因 |
| `operation` | 操作或语句的种类，如存储操作、SQL 首个关键字、Presence 帧种类 |
| `protocol` | 连接或 listener 的协议，如 `http`、`websocket`、`tcp`、`udp` |
| `mode`、`trigger` | Task 的执行模式；Task 的接纳方式（`now`、`after`、`cron`） |
| `scope` | 判定所在的范围，如 `local`、`remote`、`admission` |
| `name` | 声明名或登记名：Task、Event、plugin、replay ring |
| `guard`、`index`、`channel`、`queue`、`locale` | auth guard、search 索引、notify 渠道、Task 队列与语言 |
| `phase`、`state` | 执行阶段（含 Task panic 的 `normal`、`map`、`reduce` 与写超时的 `write`、`drain`）；对象所处的状态（含 Task 终态） |
| `source` | 工作的来源，如 Resident 的 `call`、`notify` 与 auth 存储调用的 `request`、`background` |
| `target` | 投递目标的种类，如 Fabric tell 的 `local`、`node`、`user`、`topic` |
| `class`、`method`、`route` | HTTP 状态码类别（`2xx`）、请求方法与路由模板，与 OpenTelemetry HTTP 语义一致 |
| `limit` | 触顶的限额，如 `account`、`two_factor` |
| `direction` | 时钟跳变方向，`forward` 或 `backward` |
| `peer`、`key` | Fabric 对端节点 id；PSK 轮换中验证所用的钥（`current`、`accept`） |
| `surface` | 执行 handler 的入口，与 panic 报告的同名字段一致 |
| `panic_strategy`、`kxed_version`、`app_version`、`hello_version`、`revision` | 只用于 `kxed_build_info` |
| `le` | Prometheus histogram 的桶上界 |

告警状态词表，结尾按最长匹配取词：

| 场景 | 状态词 |
| --- | --- |
| `increase(..) > 0` 的一次性事件 | `Failed`、`Rejected`、`Dropped`、`Stalled`、`Retired`、`Reaped`、`Skipped`、`Cancelled`、`Forced`、`Settled`、`Released`、`Jumped`、`Panicked`、`Skewed`、`Mismatched`、`DeadLettered`、`Saturated`、`Sustained`（事件在每个窗口都出现） |
| `rate`、比值加 `for` 的持续状态 | `Failing`（失败持续出现或失败比越过阈值）、`RatioHigh`、`RatioCritical`（同一比值的 critical 档，与 `RatioHigh` 成对）、`LatencyHigh`、`LagHigh`、`WaitHigh`、`Sustained`、`Saturated`（有界资源持续触顶并拒绝或排队）、`Stuck`（在途工作不推进）、`Growing`（积压持续变长） |
| gauge 状态 | `ProcessLocal`、`NotReady`、`Unavailable`、`Degraded`、`Undersized`、`OverCapacity`、`NeverPrimed`、`Down`、`Absent`、`Declined`（比窗口内最大值下降）、`Mismatch`（应当相等的量持续不一致）、`Silent`（对端在期限内没有消息）、`NearLimit`（用量接近上限） |

placement 是跨 Fabric 与 Resident 的独立域：Resident 侧指标前缀 `kxed_placement_`，Fabric 侧 `kxed_fabric_placement_`，告警以 `KxedPlacement` 开头。

## 8. 运维命令与参数

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 命令路径是 `<域> [<子对象>] <动作>`，每段小写 kebab-case，末段是表后动作表里的词；单段只留给框架内建命令（serve、help、about、routes、doctor、down、up、stat）；首段不取 crate 域词的 `cron`、`migrate`、`db` 见例外表。（机械：末段与单段；首段靠审查） | `auth session revoke`、`fly member update`、`token issue` | `orders reports`；应用命令 `export` | 与 Laravel `queue:retry` 的读法一致 |
| 删除类动词按对象选：实体用 create 与 delete，关系用 add 与 remove，死信用 purge，过期记录用 prune，凭据用 revoke，在途 Task 用 cancel，两步验证用 reset | `fly member remove`、`auth session prune` | 移除成员关系的 `shop member delete` | 每个动词只对应一种后果 |
| `status` 输出按对象逐行列出的状态表，`stat` 输出聚合计数 | `search status`、`session stat` | 把聚合计数命名为 `status` | 现有命令已按这个分工 |
| 必填的操作目标用位置参数，可选的过滤条件用 `--选项`；位置参数的占位名写实体名，同一 plugin 里 `--id` 只表示账户 id | `fly tenant create <TENANT> <NAME>`、`task queue pause <QUEUE>`、`task show <TASK>`、`cron run <SCHEDULE>` | 占位名写 `<ID>` 的租户参数；同一命令组里队列、计划与 Task 都显示 `<NAME>` | 帮助文本里的占位名就是参数含义 |
| 分页统一用 `--limit`（缺省 64，范围 1 到 256）加 `--after <游标>`，结果带 `next`，`value_name` 写游标的实际含义 | `--after <CURSOR>` | `--page`、`--offset` | 所有列表用同一套续读方式 |
| 批量作用于记录的命令（retry、purge）采用「`<id>...` 与 `--all` 二选一」，过滤选项写 `requires = "all"` | `notify dead retry <id>...` 或 `--all` | 不带参数就作用于全部 | 防止一次手误变成全量操作 |
| 动作结果字段名用本动作动词的过去分词，snake_case；作用于一个对象、执行后回显该对象当前状态的命令输出状态字段，不另加结果字段，状态字段本身给出结果 | retry 输出 `retried`，rekey 输出 `rekeyed`；`task queue pause`、`resume` 与 `update` 回显队列的 `paused`、`paused_until` 与 `concurrency` | retry 输出 `requeued_count` | 脚本能从命令名推出 JSON 字段名 |
| 破坏性命令（delete、purge、revoke、reset、fresh、refresh）标 `destructive`。（机械） | `fly user delete` | 没标 `destructive` 的 purge 命令 | 只在需要核对目标时提示确认 |
| 退出码按 sysexits 定义，取值表只在 [SPEC 的命令进程](SPEC.md#21-命令进程) 一节维护 | `usage_error(..)` 返回 64 | 命令里写 `std::process::exit(2)` | 脚本按退出码区分处理 |

动作表：动词 `add`、`cancel`、`check`、`create`、`delete`、`disable`、`down`、`enable`、`fresh`、`import`、`issue`、`list`、`pause`、`prune`、`purge`、`refresh`、`rekey`、`remove`、`reset`、`resume`、`retry`、`revoke`、`run`、`seed`、`show`、`touch`、`up`、`update`；名词动作只有 `status`、`stat` 与 `password`（设置密码，照 Laravel `user:password` 的读法）。检查范围是官方 crate 与示例声明的命令，只给进程测试用的夹具 crate 见例外表。

## 9. 测试与文档文件

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| 用例名是英文句子：被测对象作主语，谓语写可观察到的合同；不加 `test_`、`should_`、`it_` 前缀，统一写 `round_trip`，两个词以内的名字只留给子进程入口 `<角色>_entry`。（机械） | `a_child_panic_is_a_typed_failure_and_does_not_break_later_work`、`worker_entry` | `bulk`、`test_orders_export`、`frames_roundtrip` | 失败报告里只显示用例名 |
| src 内的测试只有三种形状：单文件 `tests.rs`；`<模块>/tests/mod.rs` 加 `<模块>/tests/<主题>.rs`；紧挨被测模块的 `<x>_tests.rs`（同目录有 `<x>.rs` 或 `<x>/mod.rs`）。不建 `*_tests` 目录，同一目录不同时有 `tests.rs` 与 `tests/`，`tests/` 下不放 `*_tests.rs`。（机械） | `check.rs` 加 `check_tests.rs`；`<模块>/tests/cache.rs` | 目录里没有 `cache.rs` 却有 `cache_tests.rs`；`backend_tests/` | 看文件名就能找到被测代码 |
| crate 内唯一的综合集成 target 叫 `<crate>/tests/integration/main.rs`，其他 target 按主题或运行环境命名，不用 crate 名 | `--test integration`、`--test storage_sql` | 以 crate 名命名的 `tests/orders/` | `-p` 已经给出了 crate |
| 测试共享的辅助模块叫 `support` 或 `<主题>_support`，对外的测试 API 模块叫 `testing`，`fixtures/` 只放数据与 consumer 工程。（机械：`helpers.rs`、`helper.rs`、`fixture.rs`、`test_*.rs`） | `support.rs`、`tls_support.rs` | `helpers.rs`、`test_utils.rs` | 共享代码只有一个固定位置 |
| 只在一种后端上成立的用例以后端名开头（`sqlite_`、`postgres_`、`mysql_`、`tidb_`、`redis_`），轮次按前缀排除；冻结、黑洞、时钟跳变这类故障组按模块组织，模块名为 `paused`、`blackholed`、`server_clock` | `postgres_released_connection_never_carries_an_uncounted_transaction` | 在轮次命令里逐条列出全名 | 新增用例不需要再登记 |
| 多实例共享同一真实存储的 ignored 合同用例以 `shared_<存储>_` 开头，必须带 `#[ignore]`。（机械） | `shared_database_contract` | 不带 `#[ignore]` 的 `shared_redis_counts_logins` | 轮次按这个名字筛选 |
| 文档文件：独立文档写 `UPPER-KEBAB.md`，目录入口写 `README.md`；教程写 `docs/guide/NN-<topic>.md`，topic 是小写 kebab，可数主题用复数，排查页 `troubleshooting.md` 不编号；英文版放在 `docs/en/` 下同路径同文件名。（机械） | `FAULT-MATRIX.md`、`04-tasks.md`、`06-residents.md` | `fault_matrix.md`、单数的 `06-room.md` | 编号表示阅读顺序和编译顺序 |
| 教程 H1 用业务名词短语，可以带「：副标题」；索引编号列表里的链接文字等于 H1 或 H1 冒号前的部分，只有 `NN-` 分篇进入编号列表。（机械） | `[TLS、HTTP/2 与 gRPC](guide/15-tls-grpc.md)` | 链接文字只写一半的 H1；排查页占一个编号 | 从索引跳转后看到的是同一个标题 |
| 验收记录叫 `<YYYY-MM-DD>-<rev8>-<kind>.md`，从 2026-10-13 起适用。（机械） | `2026-10-15-807d8616-r63.md` | `2026-10-14-aws-r1.md` | 看文件名就能定位被验证的提交 |
| 示例目录用小写 kebab，每个示例都带 README；脚本文件名用小写 kebab 加 `.sh`。（机械：脚本名） | `examples/result-dispatch`、`wait-app-endpoints.sh` | `wait_app.sh` | 现有文件都是这种写法 |

## 10. 浏览器侧名字

| 规则 | 正例 | 反例 | 理由 |
| --- | --- | --- | --- |
| browser runtime 读取的接线属性（事件、绑定、导航、上传、字段存储）写 `data-livecell-*` | `data-livecell-click`、`data-livecell-model`、`data-livecell-key` | 组件自己发明的 `data-click-target` | 看到前缀就知道改它会影响 runtime 合同，见 [LIVECELL](LIVECELL.md) |
| browser runtime 扩展读写的状态与跨组件的档位写 `data-kxed-*`；`active`、`busy`、`size`、`theme` 四个词只有带前缀的写法。（机械：Livecell 的 CSS、Rust、TypeScript 与浏览器用例） | `data-kxed-active`、`data-kxed-busy`、`data-kxed-size`、`data-kxed-theme` | 全局搜索结果与轻量筛选写 `data-active`，导航与选择器写 `data-kxed-active` | 主题作者按一个属性名就能写全部高亮与档位样式 |
| 多个组件共用、由 engine 共享样式（`components.css`、`color.css`）读取的锁定状态写 `data-kxed-*`，即使 browser runtime 不读它；只被组件自己样式读取的（如 Pagination 的 `data-disabled`）按下一行不加前缀 | 选择类控件只读时的 `data-kxed-readonly`，无 href 的 Link 与 Button 禁用时的 `data-kxed-disabled` | 自定义选择类字段只读时另写 `data-readonly` | 主题作者用一条属性选择器就能覆盖全部组件的只读或禁用外观 |
| 只由组件自己的样式读取的状态与变体不加前缀，取 Radix 与 Headless UI 的通行名 | `data-state`、`data-variant`、`data-placement`、`data-density`、`data-orientation` | `data-kxed-variant` | 与常见组件库的属性名一致，读者不用另记一套 |
| 第三方编辑器与浏览器扩展规定的属性照抄上游 | `data-trix-action`、`data-gramm` | 把 `data-trix-action` 改成 `data-kxed-trix-action` | 上游脚本按原名读取 |
| CSS class 写 `kxed-<组件>[-<部件>]`，CSS 变量写 `--kxed-<token>`，取值只读设计 token | `kxed-light-filter-trigger`、`--kxed-primary-light` | `lightFilterTrigger`、`--primary` | 不与应用自己的样式冲突，token 规则见 [SDUI 的设计系统](SDUI.md#设计系统) |
| 多选控件的已选项与 `Tag` 中文一律叫「标签」，标签上的按钮叫「移除键」；英文名各管一处：移除键的 class 是 `kxed-tag-close`，触发器上的 Backspace 接线是 `data-livecell-tag-remove`，已选项容器是 `kxed-tag-list`，私有函数与局部变量随 `tag`、`tags`，不叫 `chip`。`Chip` 与 `ChipGroup` 是另一个字段组件 | 「TreeSelect 的已选项标签带移除键」、`fn tag(text, clear_url)` | 同一个已选项写成药丸、胶囊或标签，按钮写成删除按钮；`fn chip` 产出 `.kxed-tag` | 读者按一个词就能搜到同一个部件，不和 Chip 组件混淆 |

## 11. 例外表

第一列的名字由第 12 节的机械规则从 `tools/xtask/src/code_shape/naming/exceptions.rs` 读取或在结构决策里固定；docs-check 要求那份常量里的每个名字都在本表第一列出现。

| 名字 | 豁免的规则 | 理由 |
| --- | --- | --- |
| `AppErr` | 错误类型以 `Error` 结尾 | 依赖方向规则与 CLAUDE.md 直接点名这个名字，全仓有几千处引用 |
| `Reject`、`RemoteRejection` | 错误类型以 `Error` 结尾 | 按变体匹配的 wire 拒绝结论：`Reject` 是 Fabric 投递与 `ask` 的拒绝，由 facade 导出，handler、Plugin 与测试里按变体匹配的地方遍布全仓；`RemoteRejection` 是 Task 远端执行在进入 handler 之前的拒绝，作为 `RemoteExecuteReply::Rejected` 的载荷上 wire，不经 facade 导出，只有 `TaskRouteAdapter` 的实现方可见，以 `Error` 结尾的 `RemoteExecuteError` 已是 coordinator 侧的失败分类；`BroadcastError::Rejected` 这类包装它们的错误仍以 `Error` 结尾 |
| `TaskFailure`、`SideEffectFailure` | 错误类型以 `Error` 结尾 | 实现 `CallFailure` 的调用结局，`Failure` 与 `CallFailure`、`FailureClass` 同一组词，表示带失败分类的结局而不是单个错误值 |
| `ValidationRejection` | 错误类型以 `Error` 结尾 | `Valid<..>` 的 `FromRequest::Rejection`，与 axum 的 `JsonRejection`、`FormRejection` 同一叫法 |
| `Exit` | 错误类型以 `Error` 结尾 | `supervise()` 返回的命令退出码载体，与 std 的 `ExitCode` 同一叫法，SPEC 与 UPGRADING 按 `kxed::app::Exit { code }` 描述命令失败 |
| `RequestContext`、`TraceContext` | 上下文以 `Ctx` 结尾 | 只携带数据、沿调用链传递的值类型，取行业名 |
| `PluginBuild`、`PluginRun`、`PluginStop` | 上下文以 `Ctx` 结尾；官方 plugin 句柄只用访问器取 | 名字是 Plugin 生命周期的三个阶段，与 `Plugin::build`、`start`、`stop` 一一对应；这三种上下文没有 ctx 访问器，按 Plugin 上下文合同写 `require_state::<T>()` |
| `Seed` | 上下文以 `Ctx` 结尾 | 参数读作「这一次播种」，只提供本次运行的写事务；迁移教程、FLY-GUIDE、fly-tenant 示例与 seaorm README 都写 `run(seed: &Seed<'_>)` |
| `AssetSource`、`AssetDescriptorSource` | 枚举不以 `Source` 结尾 | 取 HTML `src` 的语义，表示资源从哪里加载 |
| `SchemaSource` | 结构体不以 `Source` 结尾 | 按 `ClosureCtx` 现场给出 `Schema` 的 type-erased 提供者，含义与提供方 trait 相同，只是装箱成结构体 |
| `ChannelParams` | 不写 `Params` | 频道模式 `orders.{id}` 匹配出的路由参数，与 axum、Laravel 的 route parameters 同一叫法，不是按次传入的选项包 |
| `kxed`、`kxed-bench`、`kxed-fuzz`、`xtask`、`kxed-livecell`、`kxed-i18n` | package 名由目录推出 | facade 本名；benchmark 与 fuzz 的包名；xtask 是 Rust 生态惯例；livecell 四 crate 布局（目录 `plugins/livecell/engine` 不改名，browser runtime 产物合同固定了路径）与 i18n 目录 crate 是已定结构 |
| `gate::release` | xtask 命令以实现模块名开头 | `release` 与 `gate` 共用步骤表，是同一模块的另一条命令 |
| `.github/`、`.stdai/` | 文档文件名 `UPPER-KEBAB.md` | 文件名由 GitHub 与 stdagent 规定 |
| `tools/xtask/src/docs_check/renames/` | 测试与基准变量的前缀 | 目录里的名单登记的就是已删除的旧写法 |
| `KXED_BROWSER_CHROME` | `benchmark/` 下的变量写 `KXED_BENCH_*` | 本机 Chrome 路径是宿主专属项，doctor、gate 的浏览器步骤与 Livecell 浏览器用例共用它，不属于某个基准工具 |
| `Watchdog` | 告警名以 `Kxed` 开头 | Alertmanager dead-man's switch 的约定名 |
| `app_error` | 错误码不以 `_error` 结尾 | HTTP 通用白名单里表示未分类的应用错误 |
| `cache.time_to_idle` | 闲置期限写 `*_idle_timeout` | 照抄 moka 的 time_to_live 与 time_to_idle 成对术语 |
| `seaorm` | 名字用业务叫法，不用库名；存储实现写 `<Backend><Domain>Store` | `SeaOrmPlugin`、`SeaOrmMigrations`、`kxed-plugin-seaorm`、`kxed::plugins::seaorm` 与 facade feature `seaorm-*` 是 LAYOUT 已定的驱动选择写法。集成库名就是 plugin 名时，直接用这个库的实体、`DatabaseConnection` 与迁移实现的参考类型同样带库名前缀：auth 的 `SeaOrmAccounts`，Fly 的 `SeaOrmStore`（Resource 的数据服务，不实现某个 `<Domain>Store` trait）与 `SeaOrmAccountService`（`AccountService` 的实现）；实现存储 trait 的类型仍写 `Sql<Domain>Store`，如 `SqlAuthStore`、`SqlSessionStore`、`SqlTaskStore` |
| `authz` | 一个 crate 一个域名词 | crate、facade feature 与 `kxed_authz_*` 指标用缩写 `authz`；配置段、错误码与类型用 `authorization` |
| `Size`、`OverlaySize`、`columns_sm`、`columns_md`、`columns_lg`、`column_span_sm`、`column_span_md`、`column_span_lg` | 公开名字不缩写；分类枚举带域前缀 | `Size` 是 kxed 自己的控件四档 `Xs`、`Sm`、`Md`、`Lg`，与 Mantine 错开一档（kxed `Sm` 是 Mantine `xs`），对照见 [SDUI 尺寸体系](SDUI.md#尺寸体系)；`OverlaySize` 是 Modal 与 Drawer 的另一套宽度阶梯 `Sm`、`Md`、`Lg`、`Xl`、`Full`；两者的变体名与 `data-kxed-size` 的取值一一对应。`_sm`、`_md`、`_lg` 后缀是 `layout.css` 的三档断点（30rem、48rem、64rem），不是尺寸档；facade 只在 `kxed::plugins::livecell::sdui` 下导出 |
| `AccountService` | 一个概念只用一个名字 | livecell-boundary 规则直接点名 Fly 的账户 service 契约 |
| `kxed::command::{Table, Record}` | workspace 内不出现两个同名的公开类型 | 命令输出的表与行和 SDUI 的 `Table`、`Record` 同名不同义，分属运维命令与页面两个导入面，登记在 [GLOSSARY 的多义词](GLOSSARY.md#table-与-record) |
| `kxed::plugins::notify::Notification` | workspace 内不出现两个同名的公开类型 | 通知 plugin 的业务通知 trait 与 SDUI 页面右上角的轻提示 builder `Notification` 同名不同义，分属 notify 与 Livecell 两个导入面，登记在 [GLOSSARY 的多义词](GLOSSARY.md#notification) |
| `Denied`、`Forbidden` | 一个概念只用一个名字 | Fly 业务层叫 `Denied`（`ResourceErrorKind::Denied`、`ResourceError::denied`），runtime 与 SDUI 跟随 HTTP 403 叫 `Forbidden`（`LiveError::forbidden`、`ViewState::Forbidden`、`ResultView::forbidden`、SDUI 表格的 `RecordError::forbidden`、`ListState::forbid`，class、`data-state` 与 `sdui-*` 文案 key 同样写 `forbidden`），转换点是 `plugins/livecell/fly/src/resource/error.rs` 的四个 `From`，见 [GLOSSARY 的多义词](GLOSSARY.md#denied-与-forbidden) |
| `tasks`、`residents`、`health_checks`、`webhooks`、`templates`、`static_files` | 配置段名用 crate 的域名词 | 已发布的段名，统一单复数的改动量大而收益小 |
| `kxed_placement_`、`kxed_fabric_placement_`、`KxedPlacement` | 指标与告警的域取 crate 域名词 | placement 是跨 Fabric 与 Resident 的独立域，见第 7 节 |
| `insert`、`remove`、`flush`、`invalidate`、`put`、`head` | 删除与读取动词按语义选 | 包装 tower-sessions、moka、object_store 的 handle 沿用上游动词 |
| `guard`、`migrate`、`page`、`seed` | plugin 消耗 `self` 的配置项写 `with_x` | `AuthPlugin::guard` 与 `FlyDatabaseAccountPlugin::guard` 每次追加一个 guard，`SeaOrmPlugin::migrate::<M>(lock)` 与 `seed::<S>()` 按类型参数登记迁移器与 seeder，`LivecellPlugin::page(path, factory)?` 每次登记一个页面，与 `App::plugin` 同属装配 DSL，读作动作而不是设置一个值 |
| `TreeNode::disabled_if` | SDUI 与 Fly 的开关不收裸 `bool` | 不带渲染 ctx 的纯数据节点：`TreeNode` 的勾选联动在事件里按值判定，没有可求值的闭包上下文 |
| `LivecellAppCtx` | `Ctx` 后缀只给 framework 传给 handler 或 hook 的执行上下文 | 它不是传给 handler 或 hook 的执行上下文，是页面组件与 Resource service 在 `App::run` 之前持有、start 后才填入 `AppCtx` 的槽位，名字读作「Livecell 一侧的 `AppCtx`」；与 ctx 扩展 trait `AppCtxLivecell` 的区别登记在 [GLOSSARY 的平行类型](GLOSSARY.md#平行类型) |
| `Rule::not_in` | `_in` 只表示在参数给出的上下文里求值 | 照抄 Laravel 校验规则名 `not_in`；肯定式 `in` 是 Rust 关键字，写 `in_values` |
| `cron`、`migrate`、`db` | 运维命令首段用 crate 的域名词 | 沿用 Laravel `schedule:list`、`migrate`、`db:seed` 的读法：Cron 计划与 Task 队列是两类对象，`cron list` 与 `task queue list` 分开列出；`migrate up` 与 `db seed` 是运维人员熟悉的写法 |
| `kxed-gates`、`kxed-saturate`、`kxed-surfaces` | 多个二进制叫 `kxed-<领域>-<角色>` | 跨 Task、Event、Fabric、HTTP 与 plugin 的门禁、饱和与性能面工具，没有单一领域；名字已写进 verify-all、perf-smoke、AWS 脚本与按 revision 保存的验收记录 |
| `tests/runtime` | 测试 target 按主题命名 | 仓库根 `tests/` 下的进程验证目录是已定布局 |
| `crates/smoke/` | 命令末段是动作表里的词 | 只给进程测试用的夹具 binary，命令名是测试场景名（`smoke greet`、`probe ping`），不编进任何应用 |
| 2026-10-12 及以前的验收记录文件名 | 验收记录命名 | 历史记录不改名，规则从 2026-10-13 起按日期生效 |
| `Handles::handle`、`Resident::Error`、`TaskSpec::Error` | 无命名规则；登记供编译报错里查名字 | 用户实现的公开 trait 成员，不是隐藏名；rustc 的 E0277 附加行把它们写成定义处的路径，解读同下一行 |
| `erased_entry`、`ErasedCommand`、`CommandArg`、`ConfigCheckOutcome`、`HandlesAttribute`、`anon_assoc`、`dispatch_local_until`、`dispatch_reply_bytes` | 无命名规则；登记供编译报错里查名字 | 宏展开用的框架内部名，用户不会实现也不会调用，以首条报错为准；rustc 在宏的 E0277 里附加的 `required by a bound in ..` 与 `the trait .. is not implemented for ..` 两行按定义处的路径写出它们，`on_unimplemented` 与 `#[diagnostic::do_not_recommend]` 改不了这两行；`{anon_assoc#0}` 是 rustc 给 `Handles::handle` 返回的 future 起的名字，出现在 `handle` 返回类型不符的 E0271 里；首行、标签与 note 由 `on_unimplemented` 给出，解读见 [macros README 的 E0277 报错](../crates/macros/README.md#e0277-报错) |
| `TaskErrorIsSerializable`、`TaskErrorMustBeSerializable`、`ResidentErrorCrossesProcesses`、`ResidentErrorMustCrossProcesses`、`DispatchReplyCrossesProcesses`、`DispatchReplyMustCrossProcesses`、`ConfigSectionIsDeserializable`、`ConfigSectionMustDeserialize` | 无命名规则；登记供编译报错里查名字 | `#[task]`、`#[resident]`、`#[dispatch]` 与 `#[derive(ConfigSection)]` 在展开处生成的私有标记 trait 与守卫 struct，只用来承载 `on_unimplemented` 的首行报错；help 与 note 行会写出它们（`ConfigSection` 的两个带 `_::` 前缀），用户不用实现，按首行改法修正即可 |

## 12. 机械检查的出处

规则误判时收窄规则本身，不按文件豁免；确属例外的名字登记在 `tools/xtask/src/code_shape/naming/exceptions.rs` 并写进第 11 节。

| 规则 | 步骤 | 实现 |
| --- | --- | --- |
| package 名由目录推出，示例不写 `[[bin]]`，benchmark 二进制路径，feature 是 kebab-case，crate 内以后端名结尾的 feature 写 `storage-<db>`（数据库与 Redis 驱动 crate、每一项都转发依赖同名 feature 的镜像除外），facade feature 名对应内层 feature | `manifest-check` | `tools/xtask/src/manifest_check/naming.rs` |
| 生产模块不叫 `errors`、`utils` 一类，模块名不连写类型名，测试文件的三种形状与辅助模块名 | `code-shape` | `tools/xtask/src/code_shape/naming/modules.rs` |
| 公开类型后缀（`Err`、`Fut`、`Reg`、`Decl`、`Opts`、`Params`、`Stats`、`Context`），实现或 derive `Error` 的公开类型以 `Error` 结尾，配置段以 `Config` 结尾，带 `Deserialize` 的 `*Settings`，`*Source` 的 enum 与不以 `Shared` 开头的 struct，裸 `Kind`，裸 `Mode` 与 `Policy` 的 enum 与 struct | `code-shape` | `tools/xtask/src/code_shape/naming/types.rs` |
| `_of` 函数的第一个参数不是记录 id（名字 `id`、`*_id` 或类型 `i64`、`u64`），`_in` 函数的第一个参数不是连接或事务（名字 `connection`、`conn`、`db`、`transaction`、`txn` 或类型含 `Transaction`），不声明 `_with_timeout` 函数，`_for` 函数的第一个参数不是 `Instant`，有 receiver、第一个参数叫 `guard` 或 `name`、不另收 `Duration` 的方法不以 `_for` 结尾，`x_error_of` 返回 `AppErr` 且 `x` 不是 `app`、`app_err`，没有 receiver 的 `into_x_error` 参数含 `AppErr`、返回值不含，不声明 `_error_from` 函数，不声明以 `_locally` 结尾的函数，不声明名字就是 `localized` 的函数 | `code-shape` | `tools/xtask/src/code_shape/naming/methods.rs` |
| 名字含 `trusted`、没有 receiver、返回 `Self` 的 `pub fn` 以 `_unchecked` 结尾 | `code-shape` | `tools/xtask/src/code_shape/naming/unchecked.rs` |
| 返回 `bool` 的 `pub fn` 与 `pub trait` 块内的方法（trait 方法没有 `pub` 也检查）以谓词前缀、`predicates::THIRD_PERSON` 登记的第三人称动词或动作动词开头 | `code-shape` | `tools/xtask/src/code_shape/naming/predicates.rs` |
| 同一个 impl 里不同时有返回 `Self` 或 `Result<Self, _>` 的公开 `x(self, ..)` 与 `with_x(self, ..)`，也不同时有 `x(self, ..)` 与 `x_using(self, ..)`；`*Plugin`、`*Options`、`*Service`、`*Store` 与 `*Guard` 上返回 `Self` 或 `Result<Self, _>` 的公开 `x(self, ..)` 写 `with_` 或 `without_`；收 `&self` 或 `&mut self` 的公开 `with_x` 返回 `Self` 或所在类型，把借用交给闭包的作用域访问除外；第一个参数收 `IntoClosure<bool>` 的公开 setter 以 `_if` 结尾，`setters::STATES` 登记的状态词除外；消耗 `self` 的 setter 不以 `wrap_`、`append_` 开头 | `code-shape` | `tools/xtask/src/code_shape/naming/setters.rs` |
| SDUI、Fly 与 engine（`plugins/livecell/engine/src/elements/` 除外）里第一个参数收 `bool` 的公开 setter 以 `with_` 开头或登记在例外表，无参 setter 不以 `show_`、`hide_` 开头，无参的 `with_x()` 不以 `able` 结尾，有收闭包 `visible` 的 impl 同时有 `hidden_if` | `code-shape` | `tools/xtask/src/code_shape/naming/switches.rs` |
| 生产代码里类型含整数的 `pub` 字段与函数（返回值含整数）不以 `_millis`、`_seconds` 结尾；同文件 `"kxed_.._<名字>"` 指标的快照字段除外 | `code-shape` | `tools/xtask/src/code_shape/naming/durations.rs` |
| `stat --remote` 的汇总列（`node`、`pid`、`version`、`uptime_secs` 除外）是节点快照的 `<段>_<字段>`，presence 段可只写字段名；`total` 的键是汇总列或 `node_count`、`reachable`、`versions` | `code-shape` | `tools/xtask/src/code_shape/naming/stat_totals.rs` |
| tracing 字段不叫 `detail`、`err`、`op`（带或不带 `%`、`?`，含简写字段），时长不用 `?` 打印，也不用只含一个 Debug 占位的 `format!` 转成文本 | `code-shape` | `tools/xtask/src/code_shape/naming/fields.rs` |
| 固有 `impl <X>Metrics` 块里返回 `u64` 的 `pub fn`，以及任一固有 impl 里返回 `u64` 或 `usize`、只读同文件中仅经 `fetch_add` 累加的原子，或整个方法体是一个以 `<x>_total(..)` 调用收尾的表达式的 `pub fn`，以 `_total` 结尾；计数在别的文件累加、经 helper 读原子，或委托给外部 crate 计数器的 getter 靠审查；`pub fn <x>_total` 的参数不收 `impl AsRef<str>` 与 `impl Into<String>`，名为 `operation`、`source`、`reason`、`outcome` 的参数不收 `&str` 与 `String` | `code-shape` | `tools/xtask/src/code_shape/naming/counters.rs` |
| 用例名前缀、`roundtrip`、两词以内只给 `_entry`、`shared_` 后面是 `database_` 或 `redis_` 且必须 `#[ignore]` | `code-shape` | `tools/xtask/src/code_shape/naming/cases.rs` |
| 测试与基准变量的前缀顺序，测试代码、测试 shell 脚本与浏览器端到端用例读写的单下划线变量以 `KXED_TEST_` 开头，`benchmark/` 下的单下划线变量以 `KXED_BENCH_` 开头，整数时长的单位后缀只有 `_SECS`、`_MS`，`.env` 环境文件与 Caddyfile 里的单下划线变量只有引导变量、构建参数、测试与基准变量、仓库工具变量与宿主专属项 | `code-shape` | `tools/xtask/src/code_shape/naming/vars.rs` |
| span 名点分，每个 `trace::instrument` 的名字在 `crates/kxed/src/telemetry/span.rs` 有一行同名的 span 字面量，每一行都有调用方 | `code-shape` | `tools/xtask/src/code_shape/naming/spans.rs` |
| xtask 命令名以实现模块名开头、入口函数叫 `run` | `code-shape` | `tools/xtask/src/code_shape/naming/xtask_commands.rs` |
| Livecell 的 `active`、`busy`、`size`、`theme` 只写 `data-kxed-*` | `code-shape` | `tools/xtask/src/code_shape/naming/browser.rs` |
| 例外表覆盖全部例外常量，「组件开关」的状态词清单与 `setters::STATES` 逐词相同 | `docs-check` | `tools/xtask/src/docs_check/naming_exceptions.rs` |
| 独立文档、验收记录与脚本的文件名 | `docs-check` | `tools/xtask/src/docs_check/doc_names.rs` |
| 教程索引的链接文字等于 H1，排查页不进编号列表 | `docs-check` | `tools/xtask/src/docs_check/guide_pages.rs` |
| compose 宿主变量与配置键同名，生产代码的单下划线变量只有引导变量，部署、示例与测试文档代码块里的单下划线变量只有引导变量、测试与基准变量、仓库工具变量、构建参数与宿主专属项 | `docs-check` | `tools/xtask/src/docs_check/env_names.rs` |
| 配置键的时间词、`in_flight`、`previous_` 位置、否定式开关、`<x>_id` 与子表并存 | `docs-check` | `tools/xtask/src/docs_check/config_names.rs` |
| 错误码的域前缀、白名单、末尾情形词与 `invalid_` 之后的域词 | `docs-check` | `tools/xtask/src/docs_check/code_names.rs` |
| 指标的 `in_flight`、`_in_flight` 与 `_limit` 前的单数主语、对象计数 gauge 不以状态词或分词结尾、上限写 `_limit` 不写 `_max_<名词>`、结局后缀不写过去分词 | `docs-check` | `tools/xtask/src/docs_check/metric_names.rs` |
| 告警名的前缀、字符、结尾属于状态词表、`increase(..) > 0` 以过去分词收尾；不查域词 | `docs-check` | `tools/xtask/src/docs_check/alerts.rs` |
| 命令末段是动作表里的词、单段只给内建命令、破坏性动作带 `destructive`；夹具 crate 的命令不查 | `docs-check` | `tools/xtask/src/docs_check/command_verbs.rs`、`tools/xtask/src/docs_check/command_names.rs` |

其余规则（域词一致、运维命令首段、`require_` 的语义、`_of` 返回值是否由参数推出、`_in` 的参数是否是上下文、回原页面的参数写 `return_to`、取文案方法只收 `&impl PageLanguage` 与 `_localized` 变体、`catalog` 只作 getter、访问器形态、上下文参数名 `ctx`、不实现 `Error` 的错误位类型、日志 target、标签词表、分页与批量参数、结果字段的过去分词、平行类型登记、`_CHILD_` 段、`data-livecell-*` 与不带前缀的 data 属性、CSS class 与变量名、`/stat` 与 `*MetricsSnapshot` 字段跟随 gauge 与计数器名并与指标同一提交改名、SDUI 与 Fly 里一个类型归入裸名 DSL 还是 `with_<字段>` 值）靠审查时对照本文。
