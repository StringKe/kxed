# 运行期动态设置

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

将代码里用 `#[derive(SettingsGroup)]` 声明的业务配置结构体持久化在业务数据库 `kxed_settings` 表中，支持运营人员在服务运行期随时修改、乐观锁防并发覆盖、多实例自动刷新，以及在 Fly 管理后台自动生成可视化设置表单页。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的动态设置与数据库特性（同时开启 `livecell-fly` 时自动解锁后台设置页面 `SettingsPage`；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["settings", "seaorm-sqlite"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "settings",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

将 `SettingsPlugin::migrations()` 并入应用迁移，声明设置组结构体，即可在业务 Procedure 中通过 `ctx.settings::<T>()` 读取、通过 `ctx.save_settings(&val, version)` 带版本保存：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::settings::{SettingsGroup, SettingsPlugin};
use kxed::prelude::*;

#[derive(SettingsGroup, Serialize, Deserialize, Default, Clone, ToSchema)]
#[settings(label = "计费规则")]
pub struct BillingSettings {
    #[settings(label = "免费试用天数")]
    pub trial_days: u32,
    #[settings(label = "发票号前缀")]
    pub invoice_prefix: String,
}

#[query(name = "settings.billing", get = "/api/settings/billing")]
pub async fn get_billing(ctx: &AppCtx) -> Result<BillingSettings, AppErr> {
    let (billing, _version) = ctx.settings::<BillingSettings>().await?;
    Ok(billing)
}

#[mutation(name = "settings.update_prefix", put = "/api/settings/prefix")]
pub async fn update_prefix(ctx: &AppCtx, prefix: String) -> Result<i64, AppErr> {
    let (mut billing, version) = ctx.settings::<BillingSettings>().await?;
    billing.invoice_prefix = prefix;
    ctx.save_settings(&billing, version).await
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(SettingsPlugin::new())
        .run()
        .await
}
```

子 crate 独立接入与迁移并入示例：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_plugins::settings::{AppCtxSettings, SettingsGroup, SettingsPlugin};
use serde::{Deserialize, Serialize};

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SettingsPlugin::migrations()
    }
}

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(label = "Billing")]
struct Billing {
    #[settings(label = "Trial days")]
    trial_days: u32,
    invoice_prefix: String,
}

fn plugins() -> (SeaOrmPlugin, SettingsPlugin) {
    (SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app")), SettingsPlugin::new())
}

async fn read_trial_days(ctx: AppCtx) -> Result<u32, AppErr> {
    let (billing, _version) = ctx.settings::<Billing>().await?;
    Ok(billing.trial_days)
}
```

## 核心用法

### 设置组演进、乐观锁与审计日志

- **平滑增删字段与防重名**：尚未保存过的设置组返回 `T::default()` 与版本号 `0`；后续版本新增的字段自动取 `Default` 值，删除或改名前遗留的未知 JSON 键在保存时原样保留（回退上一版本代码不丢数据）。同一二进制内两个类型声明相同组名会在 `config check` 与启动期直接报错拦截（派生宏参数详见 [kxed-macros](../../macros/README.md)）。
- **乐观锁防并发覆盖**：`ctx.save_settings(&value, version)` 核对传入版本号并在成功时返回 `version + 1`；若其他人已抢先修改，返回 409 `settings_version_conflict`（整组 JSON 超过 `MAX_SETTINGS_BYTES` 65,535 字节返 422 `settings_too_large`）。
- **修改留痕脱敏审计**：调用 `SettingsPlugin::new().with_audit_log()` 后，每次成功保存都会在同一数据库事务内向 `kxed_audit_log` 写入一条记录（仅记录组名、新版本号与发生变化的字段名列表，绝不把可能含密钥的字段值写进只追加审计表；需在迁移中包含 `audit::history_migrations()`，见 [审计变更历史](../../../docs/AUDIT.md#变更历史)）。

### Fly 设置页

同时启用 `settings` 与 `livecell-fly` 特性时，`SettingsPage<T>` 根据结构体字段自动渲染后台可视化编辑页（`bool` 渲染为开关、数值为数字框、`String` 为输入框、`Option<T>` 允许留空，完整示例见 [fly-tenant](../../../examples/fly-tenant/README.md)）：

<!-- 不编译：Fly 运维面板挂载示意，上下文变量取自应用 Panel 组装代码 -->
```rust,ignore
use kxed::plugins::settings::SettingsPage;

let billing = SettingsPage::<Billing>::new(AppCtx::new(ctx.app_state()), operators.clone(), role_of.clone())
    .map_err(|error| error.to_string())?;
let gate = billing.clone();
Panel::new("ops", "/ops", accounts)
    .authorized_page("/settings/billing", "Billing", move || billing.clone(), move |viewer| gate.allows(viewer))
    .register(&runtime)
    .map_err(|error| error.to_string())?;
```

- **权限守护与冲突保护**：仅允许匹配 `Operators` 租户与角色的运维人员访问和保存（无权限返 403）；多人同时打开编辑时自动跟踪初始版本号，发生冲突时保留当前输入并提示「重新加载」，跨节点重挂后同样保留冲突保护。支持 `label_key` / `help_key` 多语言翻译。

## Config

| key | default | contract |
|---|---:|---|
| `settings.refresh_interval` | `5s` | 后台重读 `kxed_settings` 表的等待间隔，范围 `10ms..=10m` |

## 运行期边界与错误码

### N>1 的一致性

每个服务进程在启动时加载全量设置快照，随后由受管后台任务 `settings-refresh` 每隔 `settings.refresh_interval` 重读数据库同步其他节点的修改；本节点自己调用 `save_settings`（或遇到 409 冲突）时立即触发重读更新本地快照。若数据库短暂抖动导致重读失败，进程继续使用上一份内存快照服务读请求；收到停机信号时立即放弃未返回的后台刷新查询，不阻塞关池退出。

### 错误状态码映射

| `SettingsError` 变体 | HTTP 状态码与错误码 | 重试与处置建议 |
|---|---|---|
| 版本号不匹配 | 409 `settings_version_conflict` | `Settled`：重新调用 `ctx.settings::<T>()` 读取最新值修改后再保存 |
| 数据库借池失败、读断连或锁冲突 | 503 `settings_unavailable` | `NotExecuted`：写入未生效，可直接重试 |
| 保存语句发出后连接中断 | 504 `settings_indeterminate` | `Indeterminate`：可能已落库，先重读核对版本与字段值，勿盲目原样重发 |
| 其他存储异常 | 500 `settings_failed` | 错误详情仅写服务端日志，响应体脱敏 |
