//! `kxed` 框架的过程宏实现，提供 Procedure、Task、Event、Resident、Dispatch、配置段、运维命令、校验派生，以及可选的 SeaORM 实体与 SettingsGroup 宏。

#![cfg_attr(docsrs, feature(doc_cfg))]

use proc_macro::TokenStream;

mod expand;
mod support;

/// 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上：mode 取自 trait 名，output 与 error 取自 `run`、`map` 或 `reduce` 的返回类型，生成 `TaskSpec` 并注册声明。
#[proc_macro_attribute]
pub fn task(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::task(attr, item)
}

/// 生成 `Event` 实现与注册；`name` 同时是跨进程声明名与 WebSocket 信封的 kind，缺省取类型名。
#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::event(attr, item)
}

/// 订阅事件：缺省只在 emit 所在进程执行一次，`every_process` 每个进程各一次，`durable` 由 `ctx.emit` 接纳的持久 Task 执行。
#[proc_macro_attribute]
pub fn on(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::on(attr, item)
}

/// 生成跨进程 dispatch 入口；`name` 缺省取函数名，重命名函数时可通过 `name = ".."` 固定线路标识以保持跨进程互通。
#[proc_macro_attribute]
pub fn dispatch(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::dispatch(attr, item)
}

/// 在业务手写的 `impl Resident for Type { .. }` 块上补齐名字、键、字节上限、`IDLE_TIMEOUT` 与消息分派，并注册 `ResidentRegistration`。
#[proc_macro_attribute]
pub fn resident(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::resident(attr, item)
}

/// 标在 `async fn` 上：只读业务函数，可加 `get = "/..."` 同时暴露标准 REST 路由，经 `ctx.call`、REST、`/_rpc`、`/_rpc/ws`、Livecell 与 Tauri 走同一条流水线。
#[proc_macro_attribute]
pub fn query(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::query(attr, item)
}

/// 标在 `async fn` 上：写业务函数，可加 `post`、`put`、`patch` 或 `delete = "/..."` 同时暴露标准 REST 路由，入口检查与错误映射与 query 相同。
#[proc_macro_attribute]
pub fn mutation(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::mutation(attr, item)
}

/// 标在 `async fn` 上：持续推送，必须返回 `Result<Streamed<T>, AppErr>`，可加 `get = "/..."` 同时暴露标准 GET SSE 路由。
#[proc_macro_attribute]
pub fn subscription(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::subscription(attr, item)
}

/// 标在 `impl Handles<Message> for Type { .. }` 上：登记消息名与处理函数，并实现 `Handles` 要求的 `HandlesAttribute`。
#[proc_macro_attribute]
pub fn handles(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::handles(attr, item)
}

/// 应用入口 `#[kxed::main] async fn main() -> kxed::Result<()>`，运行时的建立与停机由 facade 负责。
#[proc_macro_attribute]
pub fn main(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::main(attr, item)
}

/// facade prelude 的 `Serialize` derive，等价于 serde derive 加 `#[serde(crate = "kxed::serde")]`；
/// 支持泛型类型（类型参数加 `Serialize` 约束），接受全部 `#[serde(..)]` 属性。
#[proc_macro_derive(Serialize, attributes(serde))]
pub fn derive_serialize(item: TokenStream) -> TokenStream {
    expand::serde_derive(item, expand::SerdeDirection::Serialize)
}

/// facade prelude 的 `Deserialize` derive，规则同 [`derive_serialize`]。
#[proc_macro_derive(Deserialize, attributes(serde))]
pub fn derive_deserialize(item: TokenStream) -> TokenStream {
    expand::serde_derive(item, expand::SerdeDirection::Deserialize)
}

/// facade prelude 的 `Validate` derive：展开到 `kxed::garde::Validate`（无需在 `Cargo.toml` 额外依赖 `garde`），未标 `#[garde(..)]` 的字段默认跳过，标了规则（`length`、`range`、`email`、`dive` 等）的字段按 `garde` 校验。
#[proc_macro_derive(Validate, attributes(garde))]
pub fn derive_validate(item: TokenStream) -> TokenStream {
    expand::validate_derive(item)
}

/// 按变体声明业务错误的 `CallFailure`：`#[call_failure(code = "..", class = settled, status = 422, message = "..")]`；
/// `status` 另生成保留分类的 `From<E> for AppErr`，`message` 另生成 `Display` 与 `Error`，`transparent, from` 委托唯一字段并生成 `From`；
/// `class = indeterminate, after_side_effect` 生成 `From<SideEffectFailure>`，副作用之后写 `.after_side_effect()?`。
#[proc_macro_derive(CallFailure, attributes(call_failure))]
pub fn derive_call_failure(item: TokenStream) -> TokenStream {
    expand::call_failure(item)
}

/// 运维命令：`#[command(name = "orders retry")]` 给出路径，可加 `offline`、`destructive`、`owners = [P, ..]`，`about`/`long_about` 覆盖取自 rustdoc 的说明；
/// 无 `long`/`short` 的非 bool 字段是位置参数，`bool` 是 flag；`#[arg]` 接受 `long`、`short`、`default`、`range = 1..=N`、`help`、`value_name`、`required`、`conflicts_with`、`requires`。
#[proc_macro_derive(Command, attributes(command, arg))]
pub fn derive_command(item: TokenStream) -> TokenStream {
    expand::command(item)
}

/// 配置 section：namespace 缺省取类型名去掉 `Config` 后缀的 snake_case，字段写 `#[config(default = ..)]` 给缺省值，没写的字段必填；
/// 结构体上可写 `#[config(namespace = "..", check = f, owners = [Plugin], cluster_consistent = ["key"])]`，`f(&Self) -> Result<(), String>`；
/// 类型含 `Secret`/`SecretString` 的字段与 `#[config(secret)]` 字段登记为 secret，嵌套结构体里的写 `secret_keys = ["provider.api_key"]`，`config show` 不显示原值。
#[proc_macro_derive(ConfigSection, attributes(config))]
pub fn derive_config_section(item: TokenStream) -> TokenStream {
    expand::config_section(item)
}

/// facade 以 `kxed::tokio::main` 导出；转发给 Tokio 的 `main` 并指定 `crate = "kxed::tokio"`。
#[proc_macro_attribute]
pub fn tokio_main(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::runtime_entry(attr, item, "main")
}

/// facade 以 `kxed::tokio::test` 导出；转发给 Tokio 的 `test` 并指定 `crate = "kxed::tokio"`。
#[proc_macro_attribute]
pub fn tokio_test(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::runtime_entry(attr, item, "test")
}

/// 置于 `#[derive(DeriveEntityModel)]` 之前，为 `Model` 注入九个审计字段、登记启动检查并实现 `RouteBinding`（`Found` 排除软删除行）。
/// `id = i64 | Uuid | String` 选择 `*_by_id` 列类型，默认 `i64`；`behavior = false` 不生成 `ActiveModelBehavior`；`param = "post"` 指定主键参数名；`history` 写入 `kxed_audit_log`，`#[audit(redact)]` 与 `Encrypted` 列仅登记列名。
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
#[proc_macro_attribute]
pub fn audit(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::seaorm("audit", attr, item)
}

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明租户列（`i64`、`Uuid` 或 `String`，`column` 缺省 `"tenant_id"`），生成 `TenantScoped`、租户隔离 `RouteBinding` 与首参为租户来源的 `Entity::find`、`ActiveModel::insert` 等同名固有方法；与 `#[audit]`、`#[lock_version]` 叠加时先后不限。
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
#[proc_macro_attribute]
pub fn tenant(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::seaorm("tenant", attr, item)
}

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明 `i64` 版本列并生成 `lock_version::LockVersion`（`column` 缺省 `"lock_version"`）与 `ActiveModel::update_checked`；与 `#[tenant]` 叠加时首参为租户来源，两者先后不限。
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
#[proc_macro_attribute]
pub fn lock_version(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::seaorm("lock_version", attr, item)
}

/// 为结构体实现 `SettingsGroup`：组名缺省是结构体名的 snake_case，`#[settings(name = "billing", label = "Billing")]` 改写；字段可写 `#[settings(label = "..", help = "..")]`，不在设置页出现的字段写 `#[settings(skip)]`。
#[cfg(feature = "settings")]
#[cfg_attr(docsrs, doc(cfg(feature = "settings")))]
#[proc_macro_derive(SettingsGroup, attributes(settings))]
pub fn derive_settings_group(item: TokenStream) -> TokenStream {
    expand::settings_group(item)
}

/// 为汇总表主键结构体绑定 SeaORM `EntityTrait` 与唯一键列：`#[rollup(entity = path::Entity)]`，字段标 `#[rollup(column = "Variant")]`。
#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
#[proc_macro_derive(RollupKey, attributes(rollup))]
pub fn derive_rollup_key(item: TokenStream) -> TokenStream {
    expand::rollup_key(item)
}

/// 为汇总表切片结构体生成 SeaQuery `Condition`、按 200 片自动分批与日期列提取：`#[rollup(entity = path::Entity)]`，字段标 `#[rollup(column = "Variant")]` 与可选 `day`。
#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
#[proc_macro_derive(RollupSlice, attributes(rollup))]
pub fn derive_rollup_slice(item: TokenStream) -> TokenStream {
    expand::rollup_slice(item)
}

/// 为汇总表指标结构体生成默认零值、逐格差异比对与批量 Upsert 列值映射：`#[rollup(entity = path::Entity)]`，字段标 `#[rollup(column = "Variant", default = 0)]`。
#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
#[proc_macro_derive(RollupMeasures, attributes(rollup))]
pub fn derive_rollup_measures(item: TokenStream) -> TokenStream {
    expand::rollup_measures(item)
}

/// 为 Fly 领域记录结构体生成主键提取（`#[fly(id)]`）、字段常量模块、`Map`/`Record` 双向映射及行投影辅助。
#[proc_macro_derive(FlyRecord, attributes(fly))]
pub fn derive_fly_record(item: TokenStream) -> TokenStream {
    expand::fly_record(item)
}

/// 为 Fly 强类型表单结构体生成提交载荷反序列化、按字段名汇总 `FieldErrors` 与 `#[fly(trim)]` 去空白辅助。
#[proc_macro_derive(FlyForm, attributes(fly))]
pub fn derive_fly_form(item: TokenStream) -> TokenStream {
    expand::fly_form(item)
}

/// 为持有 `SeaOrmStore<E>` 的 Fly 资源结构体声明式实现 `ResourceContract`（SQL 分页、租户作用域、软删除、权限前缀门禁）。
#[proc_macro_derive(FlyResource, attributes(fly))]
pub fn derive_fly_resource(item: TokenStream) -> TokenStream {
    expand::fly_resource(item)
}
