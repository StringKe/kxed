# kxed-macros

常用宏从 `kxed::prelude` 引入。Fly 和预聚合的派生宏从对应插件模块导入。应用先按[能力表](../../docs/reference/CAPABILITIES.md)启用主包特性，再按下表选择声明方式。

## 宏速查总表

| 宏 | 用途 | 可选参数 |
| --- | --- | --- |
| `#[kxed::main]` | 应用唯一启动入口，接收 `async fn main() -> kxed::Result<()>`，分发服务与 CLI 子命令 | 无参数 |
| `#[kxed::tokio::main]`、`#[kxed::tokio::test]` | 启动 Tokio 异步函数或测试。需要框架命令分发时用 `#[kxed::main]` | 使用 Tokio 对应宏的参数，框架代填 crate 路径 |
| `#[query(...)]` | 声明只读 Procedure 契约，经 8 步流水线暴露 `/_rpc` 与可选 `get` REST / SSE 路由 | `name`、`public`、`internal`、`get`、`status`、`role`、`permission`、`can`、`rate_limit`、`recent_auth`、`errors`、`delivery`、`dispatch`、`resident(Type, key = "..")`、`group`、`risk`、`dry_run` |
| `#[mutation(...)]` | 声明写操作 Procedure 契约，支持绑定写路由、幂等标记与转入持久 Task | 同 `query`（`get` 换为 `post`/`put`/`patch`/`delete`），另支持 `idempotent`、`task` / `task(..)` |
| `#[subscription(...)]` | 声明实时事件流契约，返回 `Result<Streamed<T>, AppErr>`，支持首帧快照与断线续订 | `name`、`public`、`internal`、`get`、`role`、`permission`、`can`、`rate_limit`、`errors`、`delivery`、`topic`、`emits`、`snapshot`、`group`、`risk` |
| `#[task(...)]` | 标注在 `NormalTask` / `MapTask` / `MapReduceTask` 的 `impl` 块上注册后台任务 | `name`、`aliases`、`max_input`、`max_result`、`dead_letter`、`priority`、`queue`、`retry`、`exclusive`、`exclusive_policy`、`unique`、`unique_until`、`unique_period`、`unique_on_conflict`、`rate`、`global_concurrency`、`encrypted`、`slow` |
| `#[event(...)]` | 标注在结构体上生成 `Event` 实现并登记跨进程事件名 | `name` |
| `#[on(E, ...)]` | 将 `async fn` 注册为事件 `E` 的本机、全进程或持久订阅者 | 事件类型必填；可选 `every_process` 或 `durable`（`durable` 另支持 `name`、`aliases`） |
| `#[dispatch(...)]` | 生成跨进程计算转发函数 | `name` |
| `#[resident(...)]`、`#[handles]` | 注册有状态常驻实体及其处理的消息类型 | `resident`：`name`、`error`、`max_call`、`max_reply`、`idle`、`tick`；`handles`：`name` |
| `#[derive(Validate)]` | 零依赖生成 `garde` 参数校验实现，未标注规则的字段默认放行 | 容器与字段级 `#[garde(..)]`，见下文 [`#[derive(Validate)]`](#derivevalidate) |
| `#[derive(ConfigSection)]` | 生成类型化配置段解析与启动预检登记 | 结构体 `#[config(..)]` 与字段 `#[config(..)]` |
| `#[derive(CallFailure)]` | 为业务错误枚举声明机器码、重试分类与 HTTP 状态码 | 变体 `#[call_failure(..)]` |
| `#[derive(Command)]` | 将结构体注册为应用二进制的 CLI 运维子命令 | 结构体 `#[command(..)]` 与字段 `#[arg(..)]`，见下文 [`#[derive(Command)]`](#derivecommand) |
| `#[derive(Serialize, Deserialize)]` | prelude 内置 serde 派生，自动注入 `crate = "kxed::serde"`（自定义泛型边界改用 `kxed::serde::Deserialize`，见 [第一个应用](../../docs/guide/01-start.md)） | 标准 `#[serde(..)]` |
| `#[audit]`、`#[tenant]`、`#[lock_version]` | `seaorm` feature：SeaORM 实体审计列注入、租户作用域与乐观锁（可按任意顺序叠加） | `audit`：`id`、`behavior`、`history`、`param`、`#[audit(redact)]`；`tenant`：`column`、`param`；`lock_version`：`column` |
| `#[derive(RollupKey)]`、`RollupSlice`、`RollupMeasures` | 绑定预聚合表的键、切片条件和计算结果 | `#[rollup(entity = ...)]` 及对应列映射，见[预聚合](#预聚合的键切片与指标) |
| `#[derive(FlyRecord)]`、`FlyForm`、`FlyResource` | 生成后台记录、提交表单的解析方法或 SeaORM 资源实现 | 见 [Fly 表单、记录与资源](#fly-表单记录与资源) |
| `#[derive(SettingsGroup)]` | `settings` feature：为运行期设置组生成持久化元数据与 Fly 设置页表单字段定义 | 结构体与字段 `#[settings(..)]`：`name`、`label`、`label_key`、`help`、`help_key`、`skip` |

此外，`kxed::tokio::main` 与 `kxed::tokio::test` 自动注入 `crate = "kxed::tokio"` 供独立程序与测试使用。未知参数或不支持的参数名（如 `identity`、`namespace`、`message`、`version`、`once`）均在编译期拦截并提示正确写法。

## `#[query]`、`#[mutation]` 与 `#[subscription]`

三类契约宏标注在自由无泛型 `async fn` 上，首参固定为 `ctx: &AppCtx`，其后按序可接至多一个 `Found<E>` 与一个输入结构体 `I`，详见 [Procedure 参考](../../docs/reference/PROCEDURE.md)。

<!-- 不编译：独立的契约声明示意，OrderView 由业务模块定义 -->
```rust,ignore
#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateOrder {
    #[garde(length(chars, min = 1, max = 64))]
    pub sku: String,
    #[garde(range(min = 1, max = 100))]
    pub qty: u32,
}

#[mutation(name = "orders.create", post = "/api/orders", status = 201)]
pub async fn create_order(_ctx: &AppCtx, input: CreateOrder) -> Result<OrderView, AppErr> { .. }
```

| 属性 | 适用范围 | 作用与编译期约束 |
| --- | --- | --- |
| `name = "orders.create"` | 全部 | 点分小写契约名，省略取函数名；`task.`、`session.`、`upload.`、`auth.`、`ops.` 为框架保留前缀 |
| `public` / `internal` | 全部 | `public` 放行匿名访问（与权限及执行位置属性互斥）；`internal` 仅限进程内 `ctx.call` 调用，不可绑 HTTP 路由 |
| `get` / `post` / `put` / `patch` / `delete` | 对应契约 | 挂载标准 REST 路由（以 `/` 开头，禁占 `/_rpc`、探针与 `/stat`，占位符须为完整段 `{field}` 且不重名） |
| `status = 201` | `query`、`mutation` | 指定 REST 路由成功状态码（`200..=299`），须配合 HTTP 路由属性使用 |
| `role`、`permission`、`can` | 全部 | 角色、权限与对象级 `Policy` 校验（单值或满足其一的列表，重复写表示全部满足；`can` 与 `Found<E>` 参数必须成对出现） |
| `rate_limit`、`recent_auth`、`idempotent`、`errors` | 见上表 | 分别声明 `RateQuota` 限流、近期密码确认时长（如 `"15m"`）、写操作幂等标记与 `ErrorCode` 文档列表 |
| `dispatch`、`task(..)`、`resident(Type, key = "field")` | `query`、`mutation` | 指定转发执行、转入持久后台任务（返回 `TaskRef`）或按字段路由到 `Resident`（签名为 `(&AppCtx, &mut Type, Input)`） |
| `delivery`、`topic`、`emits`、`snapshot` | 流与订阅 | 配置流投递级别（`lossy` / `reliable`，缺省 `ordered`）、含单个 `{field}` 的订阅主题、覆盖事件类型与首帧快照函数 |
| `group`、`risk`、`dry_run` | 全部（`dry_run` 不支持订阅） | 治理分组、风险等级与演练声明，取值见 [Procedure 参考](../../docs/reference/PROCEDURE.md) |

## `#[derive(Validate)]`

由 `kxed::prelude::*` 与 `kxed_core` 直接导出，支持结构体与枚举，未标 `#[garde(..)]` 的字段默认跳过：

<!-- 不编译：独立的校验派生示例 -->
```rust,ignore
#[derive(Deserialize, Validate)]
pub struct RegisterInput {
    #[garde(ascii, length(chars, min = 3, max = 32))]
    pub username: String,
    #[garde(email)]
    pub email: String,
    #[garde(length(chars, min = 12, max = 128))]
    pub password: String,
    #[garde(matches(password))]
    pub password_confirm: String,
    pub nickname: Option<String>, // 未标 #[garde(..)]，默认跳过
}
```

| 位置与规则 | 写法示例 | 作用 |
| --- | --- | --- |
| 容器级属性 | `#[garde(allow_unvalidated)]`、`transparent`、`custom(fn_name)` | 兼容空规则/单字段包装标记，或执行 `fn(&Self, &()) -> Result<(), garde::Error>` 跨字段校验 |
| 字段控制 | `skip`、`dive`、`rename = "user_email"`、`custom(fn_name)` | 显式跳过、递归校验嵌套类型、覆盖报错路径名或自定义字段校验 |
| 长度与数值范围 | `length(chars, min = 1, max = 64)`、`range(min = 1, max = 100)` | 校验长度（支持 `simple`、`bytes`、`chars`、`graphemes`、`utf16`）或上下界；`equal` 与 `min`/`max` 互斥 |
| 字符串与格式 | `ascii`、`alphanumeric`、`email`、`url`、`ip` / `ipv4` / `ipv6`、`credit_card`、`phone_number` | 校验常用字符集与标准格式 |
| 匹配与非空 | `required`、`contains(..)`、`prefix(..)`、`suffix(..)`、`pattern("..")`、`matches(field)` | 校验 `Option` 非空、子串前后缀、静态编译正则或与同结构体另一字段相等 |

需使用集合元素级 `inner(..)` 或带自定义 `Context` 时，在 `Cargo.toml` 显式引入 `garde` 并改写 `#[derive(kxed::garde::Validate)]`。

## `#[task]`、`#[on]`、`#[dispatch]` 与形状指纹

### `#[task]` 约束

参数默认值见 [TASK 第 1 节](../runtime/docs/TASK.md#1-封闭类型和声明)。任务结构体须派生 `Serialize + Deserialize`，返回错误同样必须可序列化（不可用 `kxed::Result` 的 `Box<dyn Error>`，否则报 ``cannot be a Task error: Task errors are stored with the task record and must be Serialize + Deserialize``）：

<!-- 不编译：`run` 的函数体是省略号示意 -->
```rust,ignore
#[derive(Serialize, Deserialize)]
 pub(crate) struct WordCount { text: String }

#[task]
impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> { .. }
}
```

- 定义了 `async fn failed` 时自动置 `TaskSpec::FAILED_HOOK = true`；`rate` 与 `global_concurrency` 仅限 `NormalTask`。
- `retry = "at_least_once"` 要求对应错误类型实现 `CallFailure`（否则触发 `RetryNeedsCallFailure` / `RetryNeedsChildCallFailure`）。

### `#[on]` 与 `#[dispatch]`

- **`#[on]`**：签名为 `async fn h(event: E)` 或 `async fn h(ctx: &AppCtx, event: E)`（`durable` 首参也支持 `&TaskCtx`，错误类型 `E2` 须实现 `CallFailure`，未实现时报 `` `E2` does not implement `CallFailure`, so its failure class is unknown ``，详见 [EVENT 第 1 节](../runtime/docs/EVENT.md#1-发布与投递)）。
- **`#[dispatch]`**：首参须为 `ctx: &AppCtx`（生成的公开入口泛化为 `&impl AsRef<AppCtx>`），返回值须显式写成 `Result<T, E>` 且 `T`、`E` 均可序列化（否则报 `` `Result<u32, ChargeError>` cannot be a #[dispatch] return type: the reply crosses processes, so the value and the error must be Serialize + Deserialize ``），`E` 须实现 `From<kxed::dispatch::DispatchError>`。

### 跨进程名字与 64 位形状指纹

宏在编译时根据声明计算 64 位 FNV-1a 指纹。节点间声明不兼容时，可以据此定位差异。

| 声明 | 参与计算的内容 |
| --- | --- |
| `#[task]` | 模式、输入与返回类型 |
| `#[event]` | 字段和 serde 属性 |
| `#[dispatch]` | 参数与返回类型 |
| `#[resident]` | 错误类型的字面名 |
| `#[handles]` | 消息与回复类型 |

[Resident](../runtime/docs/RESIDENT.md#2-声明) 错误必须实现 `Serialize + Deserialize + Clone`。接口更名先核对[别名规则](../../docs/reference/SPEC.md#712-跨进程名字与改名)和[载荷兼容](../../docs/reference/SPEC.md#710-载荷编码与兼容)。

## `#[derive(ConfigSection)]` 与 `#[derive(CallFailure)]`

<!-- 不编译：`check_chat` 的函数体是省略号示意 -->
```rust,ignore
#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> { .. }
```

- **`ConfigSection`**：结构体支持 `namespace = ".."`、`check = fn_name`、`owners = [Plugin]`、`cluster_consistent = ["key"]`、`secret_keys = ["sub.key"]`；字段支持 `default = value` 与 `secret`（未设 `default` 的非 `Option` 字段为必填，禁用 `#[serde(rename_all)]`，归属规则见 [配置参考](../../docs/reference/CONFIGURATION.md#section-的归属)）。
- **`CallFailure`**：枚举变体标注 `#[call_failure(code = "..")]`，可组合 `class`、`executed`、`status`、`message` 或 `transparent`（加 `from` 生成 `From` 实现；`class = indeterminate` 加 `after_side_effect` 生成 `From<SideEffectFailure>`，详见 [SPEC 第 7.8 节](../../docs/reference/SPEC.md#78-result-dispatch) 与 [术语表](../../docs/reference/GLOSSARY.md#失败分类)）。

## `#[derive(Command)]`

将具名字段结构体注册为应用二进制的 CLI 子命令（退出码见 [SPEC 第 2 节](../../docs/reference/SPEC.md#2-应用依赖和入口)，实战见 [运维命令](../../docs/guide/04-commands.md)）：

<!-- 不编译：`run` 的函数体是省略号示意 -->
```rust,ignore
/// 为一张订单提交扣款，由服务进程执行。
#[derive(Command)]
#[command(name = "orders charge create")]
pub(crate) struct ChargeOrder {
    /// 订单号
    order: u64,
    #[arg(long, short, default = 1, range = 1..=10)]
    attempts: u32,
    #[arg(long)]
    dry_run: bool,
}

impl Command for ChargeOrder {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> { .. }
}
```

| 位置 | 可用属性 | 规则 |
| --- | --- | --- |
| 结构体 `#[command(..)]` | `name`（必填）、`about`、`long_about`、`offline`、`destructive`、`owners = [P]` | `name` 为空格分隔小写路径（禁以 `serve` / `help` 开头）；`destructive` 自动注入 `--force`（字段名禁叫 `force`） |
| 字段 `#[arg(..)]` | `long`、`short`、`default`、`range`、`help`、`value_name`、`required`、`conflicts_with`、`requires`、`required_unless` | 未标 `long`/`short` 的非 `bool` 字段按位置解析（`Vec<T>` 排末尾）；禁占全局保留名 `json`、`color`、`env`、`verbose`、`help`、`version`（短名 `v`、`h`、`V`） |

## 可选特性：`seaorm` 与 `settings`

`kxed-macros` 提供两个零额外运行时依赖的可选 Cargo features：

- **`seaorm`**：启用 `#[audit]`、`#[tenant]`、`#[lock_version]` 三个 SeaORM 实体属性宏，展开路径优先匹配 `kxed::plugins::seaorm`，直接依赖 `kxed-plugins` 时回退到 `kxed_plugins::seaorm`。三者可在 `#[derive(DeriveEntityModel)]` 上方按任意顺序叠加。
- **`settings`**：启用 `#[derive(SettingsGroup)]` 派生宏，展开路径优先匹配 `kxed::plugins::settings`，直接依赖 `kxed-plugins` 时回退到 `kxed_plugins::settings`，支持 `name`、`label` / `label_key`、`help` / `help_key` 与 `skip` 属性。

## 预聚合的键、切片与指标

开启 `rollups`，从 `kxed::plugins::rollups` 导入派生宏。[预聚合教程](../../docs/guide/30-rollups.md)使用同一张汇总表展示三种结构如何配合。

| 派生宏 | 声明内容 | 修改后怎么检查 |
| --- | --- | --- |
| `RollupKey` | 每行汇总结果的唯一键及其实体列 | 两个不同分组不能覆盖到同一行 |
| `RollupSlice` | 一轮计算要替换的切片条件 | 重新计算一个时间段后，其他时间段保持原值 |
| `RollupMeasures` | 指标列与默认值 | 迟到数据触发重算时，不应把上次结果重复累加 |

`#[rollup(entity = path::Entity)]` 指向目标实体。`column` 对应列枚举的变体名。唯一约束、时间边界与发布水位仍需按[存储规则](../plugins/docs/ROLLUPS.md)配置。

## Fly 表单、记录与资源

开启 `livecell-fly` 后从 `kxed::plugins::livecell::fly` 导入宏。先用[表单与记录教程](../../docs/guide/34-fly-records.md)区分提交字段和展示字段，再接入 [Fly](../livecell/docs/FLY.md)。

- `FlyForm` 从对象提取字段。`trim` 清理字符串边界，`rename` 绑定外部名字，`default` 在缺字段时使用默认值，`skip` 忽略提交值。`from_fly_payload_errors` 保留分字段的错误，输入不是对象时使用 `_form`。
- `FlyRecord` 从显式 `#[fly(id)]` 或名为 `id` 的字段提取主键。生成字段常量、`fly_id`、`to_fly_map`、`from_fly_record` 和 `project_cells` 等方法。反向转换依赖反序列化实现，跳过和重命名的字段也要核对往返结果。
- `FlyResource` 用于连接 `SeaOrmStore` 的资源类型，使用 `livecell-fly-seaorm`。`#[fly(entity = path::Entity)]` 指定实体。具名字段默认为 `store`，可用 `store = 字段名` 改写。`permission` 与 `custom_access` 互斥。`plural` 改复数名，`custom_table` 与 `custom_actions` 换成自己写的列和动作。完整例子和属性表见[用派生宏声明资源](../livecell/docs/FLY.md#用派生宏声明资源)。检查访问规则时要覆盖看不见、只读、允许更新和提交后权限变更。

## E0277 编译诊断说明

常见误用均通过框架 trait 的 `on_unimplemented` 在首条报错直接给出修复指引：

- `#[derive(ConfigSection)]` 漏写 `Deserialize`：首行报 `` #[derive(ConfigSection)] needs `PlainConfig` to implement `Deserialize` ``。
- `#[handles]` 返回错误与所属 Resident 不一致：首行报 `` `handle` returns `Result<Charged, OrderError>`, the Resident requires `Result<Charged, LedgerError>` ``。
- `#[derive(ConfigSection)]` 的 `check` 返回错误未实现 `Display`：首行报 `` #[derive(ConfigSection)] `check = ..` requires `fn(&Self) -> Result<(), E>` with `E: Display` ``；数值字段把 `default` 写成字符串字面量时报 `` `usize` field takes a number literal; write default = 50 without quotes ``。
- `#[derive(Command)]` 漏写 `impl Command`：首行报 `` `ReplayOrder` derives Command but does not implement it ``；字段类型不支持解析时报 `` `T` cannot be a command argument ``。

首条诊断之后 rustc 打印的底层路径（如 `kxed_core::..`、`kxed_runtime::..`、`kxed_plugins::..`，见 [NAMING 例外表](../../docs/maintainers/NAMING.md#11-例外表)）无需理会，应用代码统一按 [SPEC 的公开名字与 prelude](../../docs/reference/SPEC.md#公开名字与-prelude) 使用 `kxed::*` 导出路径。本地文档生成：`cargo doc --locked -p kxed-macros --all-features --open`。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
