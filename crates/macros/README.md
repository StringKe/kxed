# kxed-macros

`kxed-macros` 是 `kxed` facade 的 procedural macro 展开实现包，不是独立的 runtime surface。应用使用 facade 再导出的宏，不直接依赖本包。

展开使用 facade `Cargo.toml` 里的实际依赖名，依赖被 rename 后仍展开到同一公开 API。注册表、编解码函数与键派生这类展开入口经 facade 时走 `kxed::__private`，不出现在 `kxed::` 根路径与主题模块里；直接依赖 capability crate 或 `kxed-core` 时走该 crate 的根路径。

## 宏一览

| 宏 | 作用 |
|---|---|
| `#[kxed::main]` | 应用入口，只接受 `async fn main() -> kxed::Result<()>`，运行时的建立与停机由 facade 负责；展开时记下命令行，`run()` 据此启动服务或执行一条运维命令，并记下构建时刻，作为 `App::cron` 的缺省代次 |
| `#[task(...)]` | 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上，生成 `TaskSpec` 并注册声明 |
| `#[event(...)]` | 生成 `Event` 实现与注册 |
| `#[on(E)]`、`#[on(E, every_process)]`、`#[on(E, durable)]` | 把一个 async fn 注册为事件 `E` 的订阅者 |
| `#[dispatch(...)]` | 生成跨进程 dispatch 入口 |
| `#[resident(...)]` | 在业务手写的 `impl Resident for Type` 块上补齐关联类型、常量与消息分派，注册 `ResidentRegistration` |
| `#[handles]` | 写在 `impl Handles<Message> for Type` 上，把一种消息登记到这个 Resident |
| `#[derive(ConfigSection)]` | 生成配置 section 的 `ConfigSection` 实现与启动前检查登记 |
| `#[derive(CallFailure)]` | 按变体声明业务错误的 code、失败分类、状态码与文案 |
| `#[derive(Command)]` | 把一个 struct 声明成应用 binary 的一条运维命令：字段是命令行参数，路径与说明进 `--help`，经 inventory 登记 |
| `#[derive(Serialize, Deserialize)]` | prelude 里的 serde derive，不必写 `#[serde(crate = "kxed::serde")]`；带泛型参数的类型（如 `Page<T>`）不能用 prelude 的 `Deserialize`，改用 `kxed::serde::Deserialize` 并写 `#[serde(crate = "kxed::serde")]`，见 [起点](../../docs/guide/01-start.md) |

`kxed::tokio::main` 与 `kxed::tokio::test` 也由本包实现：转发给 Tokio 的同名宏并补上 `crate = "kxed::tokio"`，用于不经 `App` 的程序与测试；调用方自己写了 `crate = ..` 时原样转发。

## 参数

| 宏 | 参数，都可省 |
|---|---|
| `#[kxed::main]` | 不接受参数 |
| `#[task]` | `name`、`aliases`、`max_input`、`max_result`、`dead_letter`、`priority`、`queue`、`retry`、`exclusive`、`exclusive_policy`、`unique`、`unique_until`、`rate`、`global_concurrency` |
| `#[event]` | `name` |
| `#[on]` | 事件类型路径必填；`every_process` 或 `durable`；`durable` 另可写 `name`、`aliases` |
| `#[dispatch]` | `name` |
| `#[resident]` | `name`、`error`、`max_call`、`max_reply`、`idle`、`tick` |
| `#[handles]` | `name` |
| `#[derive(Command)]` | 结构体上的 `#[command(..)]`：`name` 必填，另有 `about`、`long_about`、`offline`、`destructive`、`owners = [P]`；字段上的 `#[arg(..)]`：`long`、`short`、`default`、`range`、`help`、`value_name`、`required`、`conflicts_with`、`requires`、`required_unless`，见[下文](#derivecommand) |

各参数的含义与省略时的取值见 [SPEC 第 7.1 节](../../docs/SPEC.md#71-封闭类型和声明)，Resident 的参数见 [Resident 的声明](../../docs/RESIDENT.md#2-声明)。未知参数、重复参数和非法取值都在编译期报错，首行写出宏名并给出改法。旧参数 `identity`、`namespace`、`message` 报「改名为 `name`」，`version` 报「载荷自描述，新字段写 `#[serde(default)]`」，`kind` 报保留旧键的写法，`#[on]` 的 `once` 报「已是缺省，去掉」。

## `#[task]`

<!-- 不编译：`run` 的函数体是省略号示意 -->
```rust,ignore
#[derive(Serialize, Deserialize)]
pub(crate) struct WordCount { text: String }

#[task]
impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> { .. }
}
```

| 项 | 来源 |
|---|---|
| mode | trait 名：`NormalTask`、`MapTask`、`MapReduceTask` |
| output | `run` 或 `reduce` 返回的 `Result<O, E>` 的 `O`；map 固定为 `MapReport` |
| error | `run`、`map` 或 `reduce` 返回的 `Result<O, E>` 的 `E`；写 `Result<O>` 这类单参数别名（如应用自己的 `type Result<T> = std::result::Result<T, MyError>`）时取别名里的错误类型；错误类型要能序列化，`kxed::Result` 的 `Box<dyn Error>` 不能作 Task 错误；错误类型不能序列化时首条报错是宏生成的 ``cannot be a Task error: Task errors are stored with the task record and must be Serialize + Deserialize``，标签写出改法，其后的 `serde::Deserialize`、`serde::Serialize` 约束报错是同一个原因，改成 `Result<O, AppErr>` 或给错误类型 derive `Serialize` 与 `Deserialize` |
| child | impl 块里的 `type Child = ..;` |

impl 块里写了 `async fn failed(self, ctx: &TaskCtx, failure: TaskFailure<E>)` 的 `NormalTask` 生成 `TaskSpec::FAILED_HOOK = true`，最终失败时运行这个钩子，见 [SPEC 第 7.1 节](../../docs/SPEC.md#71-封闭类型和声明)。`exclusive` 与 `unique` 模板写错时编译失败并给出改法，引用不存在的字段由 rustc 报 E0026；`unique` 生成 `TaskSpec::unique_key`。`exclusive_policy = "skip"` 让同键后来者以 `Cancelled` 结束，`unique_until = "started"` 只挡到同键那一条开始执行；`exclusive_policy` 必须与 `exclusive` 一起写，`unique_until` 必须与 `unique` 一起写，单独写时编译失败并给出改法。`rate = "60/1m"` 生成 `TaskSpec::RATE`（`TaskRate`，窗口展开成毫秒常量），`global_concurrency = 2` 生成 `TaskSpec::GLOBAL_CONCURRENCY`，两者写错或写在 Map 与 MapReduce 上时编译失败。

struct 自己 derive `Serialize` 与 `Deserialize`。在 struct 上写 `#[task]`，或在属性里写 `mode`、`output`、`error`、`child`，编译失败并说明这些项取自 impl 块。

`retry = "at_least_once"` 要求被重试的错误类型实现 `CallFailure`：normal 检查自己的 error，map 与 map_reduce 检查 child 的 error。没有实现时 E0277 写出 `required by a bound in RetryNeedsCallFailure`，map 与 map_reduce 写出 `RetryNeedsChildCallFailure`，报错位置在 `type Child`，首行里的类型是 child 的错误类型；改法是给错误枚举加 `#[derive(kxed::CallFailure)]` 或改用 `AppErr`。error 实现了 `CallFailure` 时宏生成 `TaskSpec::call_failure`，重试按它的 `class()` 判定。

## 名字

六种声明的跨进程名字都用参数 `name`，缺省值、长度、重名报错与改名后用 `aliases` 接回旧记录的规则见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)。宏把名字派生成 64 位键（`kxed_core::key_of`）写进 wire，两条声明的键相同时 `App::start` 报错并给出两处声明。

## 载荷与形状指纹

业务载荷的编码与兼容规则见 [SPEC 第 7.10 节](../../docs/SPEC.md#710-载荷编码与兼容)。宏从声明的 token 计算一个 `u64` 指纹（FNV-1a 64），登记到 `kxed_core::wire_shapes()`，只用于指标与预检报告的诊断：

| 宏 | 计入项 |
|---|---|
| `#[task]` | mode、output、error、child |
| `#[event]` | 结构体形态、容器与字段的 `#[serde(..)]`（`crate = ..` 除外）、字段名、字段类型 |
| `#[dispatch]` | 按序参数类型（不含首参上下文）与返回类型 |
| `#[resident]` | error 类型（`error = ..`，省略时取 `async fn activate` 返回的 `Result<Self, E>` 的 `E`，写 `Result<Self>` 单参数别名时与 `#[task]` 一样取别名里的错误类型，`E` 引用 `Self` 或签名不是 `Result` 时是 `AppErr`；`kxed::Result` 的 `Box<dyn Error>` 不能作 Resident 错误，错误类型缺 `Clone`、`Serialize` 或 `Deserialize` 时首条报错是宏生成的 ``cannot be a Resident error: Resident errors cross processes and must be Serialize + Deserialize + Clone``，其后的三条约束报错是同一个原因；wire 形状指纹按错误类型的字面文本计算，同一类型一边写别名一边写全名会在 Hello 形状表里报不符） |
| `#[handles]` | 消息类型与 reply 类型 |

## `#[on]`

| 写法 | 执行 |
|---|---|
| `#[on(E)]` | 只在 emit 所在进程执行一次 |
| `#[on(E, every_process)]` | 每个进程各执行一次 |
| `#[on(E, durable)]` | `ctx.emit` 为它接纳一条持久 Task，至少执行一次 |

函数是 `async fn handler(event: E)` 或 `async fn handler(ctx: &AppCtx, event: E)`，返回 `()` 或 `Result<(), E2>`。事件参数不能省，只写上下文时编译失败，不读事件时写 `_: E`。durable 订阅的首参也可以是 `&TaskCtx`，其他订阅写 `&TaskCtx` 编译失败；上下文类型路径的末段必须是 `AppCtx` 或 `TaskCtx`，类型别名不被接受。上下文写错时首条报错与 `#[dispatch]` 一样按写法给出改法：按值或 `&mut` 提示改成共享引用，单参数的按值上下文同样提示事件不能省，引用到单段的非标准类型名（可能是别名）时提示类型路径末段，其他写法提示上下文在前、事件在后；报错里的事件类型就是 `#[on(..)]` 写的路径。durable 订阅的 `E2` 必须实现 `CallFailure`，没有实现时 E0277 指向返回类型前的 `->`，首行是 `` `E2` does not implement `CallFailure`, so its failure class is unknown ``。投递、重试与死信规则见 [SPEC 第 7.9 节](../../docs/SPEC.md#79-event)。

## `#[derive(ConfigSection)]`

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

| 属性 | 含义 |
|---|---|
| 结构体 `namespace = ".."` | 缺省取类型名去掉 `Config` 后缀的 snake_case，`ChatConfig` 是 `chat` |
| 结构体 `check = f` | `f(&Self) -> Result<(), E>`，`E: Display`（如 `String` 或 `AppErr`），错误文案带上 namespace 报出 |
| 结构体 `owners = [Plugin]` | 读取这个 section 的 plugin，可列多个 |
| 结构体 `cluster_consistent = ["key"]` | 集群内所有进程必须取相同值的键 |
| 结构体 `secret_keys = ["provider.api_key"]` | 嵌套结构体里的 secret，写相对 namespace 的键路径；derive 只看得到本结构体的字段，更深的键要在这里登记 |
| 字段 `default = value` | 缺省值按字段类型做编译期检查，字符串字面量经 `From` 转换；字段上的 `serde(with)` 同样作用于缺省值 |
| 字段 `secret` | 把这个键登记为 secret，`config show` 显示 `<redacted>`；类型里出现 `Secret` 或 `SecretString` 的字段自动登记，不必再写 |

没写 `default` 的字段是必填项，`Option` 字段缺省为 `None`。键名是字段名，单个字段可用 `#[serde(rename = "..")]` 改名，`#[serde(rename_all)]` 编译失败。secret 字段的每个 `#[serde(alias = "..")]` 与键名一并登记，按别名写的值同样显示 `<redacted>`。只依赖 `kxed-core` 的 plugin 经 core 再导出使用同一个 derive。预检与认领规则见 [配置参考](../../docs/CONFIGURATION.md#section-的归属)。

## `#[derive(CallFailure)]`

每个变体写 `#[call_failure(code = "..")]`，再按需写 `class`、`executed`、`status`、`message`，或用 `transparent` 把全部行为委托给唯一字段；`transparent` 变体再写 `from` 时生成 `From<字段类型>`，不用手写转换；`class = indeterminate` 的变体再写 `after_side_effect` 时生成 `From<SideEffectFailure>`，副作用之后的 `?` 写 `.after_side_effect()?` 落到这个变体。属性的取值、互相约束与生成的 `From<E> for AppErr`、`Display` 见 [SPEC 第 7.8 节](../../docs/SPEC.md#78-result-dispatch)，三种失败分类的含义见 [术语表](../../docs/GLOSSARY.md#失败分类)。

## `#[derive(Command)]`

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

这条命令写成 `./app orders charge create 7 --attempts 3 --dry-run`，`--attempts` 也可以写 `-a`。derive 生成参数声明与登记，命令体写在 `impl Command` 里；漏写 `impl Command` 时编译失败。结构体不能带泛型，字段要有名字或是 unit struct。

| `#[command(..)]` | 含义 |
|---|---|
| `name = "orders charge create"` | 必填。空格分隔的命令路径，每段小写 kebab-case、以字母开头；首段不能是 `serve` 或 `help` |
| `about = ".."`、`long_about = ".."` | `--help` 里的说明；缺省取类型 rustdoc 的第一段与其余各段 |
| `offline` | 只读编进 binary 的声明与配置，不启动 plugin；不写时是启动档 |
| `destructive` | 终端上确认一次，非终端要带 `--force`；`--force` 由框架加，选项不能叫 `force` |
| `owners = [P]` | owner plugin，可列多个，与 `#[config(owners = [..])]` 同一写法；命令只在任一 owner 注册时出现，不写时总是出现 |

字段类型决定参数形态，字段类型里的 `T` 要实现 `FromStr`：

| 字段类型 | 形态 |
|---|---|
| `bool` | flag，给出时为 `true`；不接受 `default`、`range`、`value_name` 与 `required` |
| `Option<T>` | 可省；不接受 `default` 与 `required` |
| `Vec<T>` | 可重复，不给时是空 `Vec`；写 `required` 后至少给一个；不接受 `default` |
| 其余 `T` | 必填；写了 `default` 后可省 |

没写 `long`、`short` 的非 `bool` 字段是位置参数，按字段顺序取值：可省的之后不能再有必填的，`Vec<T>` 只能排最后。

| `#[arg(..)]` | 含义 |
|---|---|
| `long`、`long = "dry-run"` | 选项名；裸写时取字段名并把 `_` 换成 `-` |
| `short`、`short = 'n'` | 短名；裸写时取选项名的首字母 |
| `default = 64` | 缺省值，只收字面量 |
| `range = 1..=256` | 取值范围，端点是数字字面量：闭区间 `1..=256`、半开 `1..256`，也可以只写一端，如 `1..`；范围写进帮助文本，范围外的值在解析时以 64 拒绝 |
| `help = ".."` | 参数说明；缺省取字段 rustdoc 的第一段 |
| `value_name = "N"` | 帮助里的占位名 |
| `required` | `Vec<T>` 至少给一个值 |
| `conflicts_with = "field"`、`requires = "field"` | 写本命令另一个字段的名字，可重复写；名字不是本命令的另一个字段时，报错点出写错的那个属性 |
| `required_unless = "field"` | 所列字段一个都没给时本参数必填，表达「id 或 `--all`」这类二选一；只能写在 `Option<T>` 或 `Vec<T>` 字段上，可重复写 |

选项名不能是全局选项 `json`、`color`、`env`、`verbose`、`help`、`version`，短名不能是 `v`、`h`、`V`，破坏性命令另保留 `force`；位置参数的字段名不受保留名约束。两个字段不能用同一个选项名或短名。字段类型不能从命令行文本解析时，报错首行是 `` `T` cannot be a command argument `` 并给出改法。这些都在编译期失败并给出改法，原文见 [`command_registration.stderr`](../kxed/tests/ui/fail/command_registration.stderr)。命令的两档、输出与退出码见 [SPEC 第 2 节](../../docs/SPEC.md#2-应用依赖和入口)，写法教程见 [运维命令](../../docs/guide/09-commands.md)。

## `#[dispatch]`

函数的首参必须是上下文 `ctx: &AppCtx`（参数名任意，函数体不读它时写 `_`；类型路径末段必须是 `AppCtx`，类型别名不被接受）。首参写错时报错按写法给出改法：按值或 `&mut` 提示改成 `&AppCtx`，引用到单段的非标准类型名（可能是别名）时提示类型路径末段必须是 `AppCtx`，其他类型提示首参是上下文、其余参数放在它之后。生成的公开函数首参是 `&impl AsRef<AppCtx>`，`AppCtx`、`Running`、`Ws`、`ChannelCtx`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都可以直接传，调用写 `f(&ctx, a, b)`。调用方传入的上下文决定选路与 deadline，函数体内的首参是执行进程的上下文，它不进入 wire payload。返回类型必须写出，是 `Result<T, E>`（或单参数别名），省略时宏直接报错；函数的错误类型需要 `From<kxed::dispatch::DispatchError>`。`T` 或 `E` 不能序列化时只报一条 E0277，首行是 `` `Result<u32, ChargeError>` cannot be a #[dispatch] return type: the reply crosses processes, so the value and the error must be Serialize + Deserialize ``，展开处按返回类型选路，函数体里的 serde 约束不再对同一原因连报。

生成的公开入口只保留 `doc`、`deprecated`、`must_use` 与 lint 属性，其余属性作用于执行函数体。`#[tracing::instrument]` 未写 `name` 时，span 名补为原函数名。远端已执行、应答却解不开时返回 502，code `dispatch_reply_undecodable`：handler 已经执行，调用方不应盲目重试。

## E0277 报错

漏写 `#[kxed::task]`、漏写 `#[kxed::handles]`、调用未登记的 Resident 消息、错误类型没有实现 `CallFailure`、`#[derive(ConfigSection)]` 的 `check` 函数返回值不是 `Result`、Task 或 Resident 的错误类型不能序列化、`#[derive(ConfigSection)]` 的结构体没有实现 `Deserialize`、`#[handles]` 的 `handle` 返回类型与 Resident 声明的 `Result<Reply, Error>` 不符（守卫比较整个返回类型，`kxed::Result` 与展开后不符的别名同样拦下）这几类报错，由 trait 的 `on_unimplemented` 给出首行、标签与 note，改法以这几行为准。

后四类的守卫在类型检查的较早阶段失败，所以排在 rustc 对同一原因给出的原始约束报错之前，守卫的 note 点名其后同一原因的全部报错：

- 漏写 `#[derive(Deserialize)]` 时首行是 `` #[derive(ConfigSection)] needs `PlainConfig` to implement `Deserialize` ``，其后 `serde::Deserialize<'de>` 与 `DeserializeOwned` 两条。
- Task 错误类型不能序列化时其后 `Deserialize<'de>` 与 `Serialize` 两条。
- Resident 错误类型时其后 `Clone`、`Deserialize<'de>` 与 `Serialize` 三条。
- `handle` 的返回类型不符（应答类型或错误类型不同，包括写了 `kxed::Result<T>` 或展开后错误类型不同的别名）时首行是 `` `handle` returns `Result<Charged, OrderError>`, the Resident requires `Result<Charged, LedgerError>` ``，其后 rustc 的 E0271 一条。

`#[dispatch]` 的返回值不能跨进程时只有守卫这一条，见 [`#[dispatch]`](#dispatch)。

之后几行是 rustc 自动附加的信息，写的是框架内部名，以首条报错为准：

- `required by a bound in ..` 与 `the trait .. is not implemented for ..` 按定义处的路径写出内部名，`on_unimplemented` 与 `#[diagnostic::do_not_recommend]` 都改不了这两行，这些名字登记在 [NAMING 例外表](../../docs/NAMING.md#11-例外表)：`kxed_core::command::erased_entry`（附带的源码片段里还有它的返回类型 `ErasedCommand`）、`kxed_core::command::CommandArg`、`kxed_core::ConfigCheckOutcome`、`kxed_resident::HandlesAttribute`、`kxed_resident::Handles::handle`（E0271 里写成 `Handles::handle::{anon_assoc#0}`，`{anon_assoc#0}` 是 rustc 给 `handle` 返回的 future 起的名字）、`kxed_resident::Resident::Error`、`kxed_task::TaskSpec::Error`，以及错误类型缺 `From<DispatchError>` 时 `#[dispatch]` 展开里的 `kxed::__private::dispatch_local_until` 与 `dispatch_reply_bytes`。
- `CallFailure` 报错还会列出依赖图里其他实现了它的类型。
- help 与 note 行里的 `TaskErrorIsSerializable`、`TaskErrorMustBeSerializable`、`ResidentErrorCrossesProcesses`、`ResidentErrorMustCrossProcesses`、`DispatchReplyCrossesProcesses`、`DispatchReplyMustCrossProcesses`、`_::ConfigSectionIsDeserializable` 与 `_::ConfigSectionMustDeserialize` 是宏在展开处生成的私有标记 trait 与守卫 struct，只承载首行报错，同样登记在例外表，用户不用实现。

任何 rustc 报错（含 E0599、E0308）都把 facade 再导出的类型按定义处 crate 路径打印，而代码里写的是 facade 路径。对照：`kxed_core::X` 只有 `AppCtx`、`AppErr`、`CallFailure` 等少数几个在 `kxed::X`，其余按主题在 `kxed::config`、`kxed::http`、`kxed::identity`、`kxed::command` 等模块里，或经 `kxed::prelude` 引入（例如 `kxed_core::ConfigSection` 写 `kxed::config::ConfigSection`），模块表见 [SPEC 的公开名字与 prelude](../../docs/SPEC.md#公开名字与-prelude)；`kxed_task::X` 对应 `kxed::task::X`，`kxed_resident::X` 对应 `kxed::resident::X`（例如 `kxed_resident::ResidentCtx` 就是 `kxed::resident::ResidentCtx`），`kxed_event::X` 对应 `kxed::event::X`，`kxed_presence::X` 对应 `kxed::presence::X`。应用不需要依赖这些 crate。

`check` 函数返回 `Result<(), E>` 而 `E` 没有实现 `Display`（例如 `Result<(), ()>`）时，`Result` 上的泛型实现标了 `#[diagnostic::do_not_recommend]`，首行与写 `bool` 时同一句式，是 `` #[derive(ConfigSection)] `check = ..` requires `fn(&Self) -> Result<(), E>` with `E: Display` ``，句尾写出实际的返回类型，改法是把 `E` 换成 `String` 或 `AppErr`。`#[derive(ConfigSection)]` 还有一类 E0277 由 rustc 直接给出：`#[config(default = ..)]` 的值与字段类型对不上时报 `From<..>` 约束，首行形如 ``the trait bound `std::net::SocketAddr: From<&str>` is not satisfied``，随后列出的是这个类型已有的 `From` 实现，可以忽略，改法是写字段类型的字面量。数字、`bool` 与 `String` 字段配错字面量（例如 `usize` 字段写 `default = "many"`）时宏直接报错，首行是 `` `usize` field takes a number literal; write default = 50 without quotes ``。

`#[derive(Command)]` 的两类 E0277 同样由 `on_unimplemented` 给出首行与改法：漏写 `impl Command` 时首行是 `` `ReplayOrder` derives Command but does not implement it ``，字段类型不能从命令行文本解析时首行是 `` `T` cannot be a command argument ``，note 写出改法，不列 `FromStr` 的实现清单。其后的 help 与 note 写出 `kxed_core::command::Command`、`CommandArg` 与内部登记函数 `kxed_core::command::erased_entry`，原因同上，以首行为准。

API 文档在本地用 `cargo doc --locked -p kxed-macros --open` 生成。
