# 运行时设置

[官方插件](README.md)

用 `#[derive(SettingsGroup)]` 定义设置项，交给 `SettingsPlugin` 写入 `kxed_settings`。启用 `livecell-fly` 可在后台编辑。按用户控制功能见[功能开关](FEATURES.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "settings",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

在应用的 `config` 目录下新建 `database.toml`，写入 `url = "sqlite://settings.sqlite?mode=rwc"`。启动服务时，`with_auto_migrate` 会执行 `SettingsPlugin` 声明的迁移。以下两个接口都需要登录，接入应用时还要用[认证](AUTH.md)与[授权](AUTHZ.md)限制谁能查看和修改计费规则。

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

#[derive(Serialize, Deserialize, ToSchema)]
pub struct BillingView {
    pub billing: BillingSettings,
    pub version: i64,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct UpdatePrefix {
    #[garde(length(min = 1, max = 32))]
    pub prefix: String,
    #[garde(range(min = 0))]
    pub version: i64,
}

#[query(name = "settings.billing", get = "/api/settings/billing")]
pub async fn get_billing(ctx: &AppCtx) -> Result<BillingView, AppErr> {
    let (billing, version) = ctx.settings::<BillingSettings>().await?;
    Ok(BillingView { billing, version })
}

#[mutation(name = "settings.update_prefix", put = "/api/settings/prefix")]
pub async fn update_prefix(ctx: &AppCtx, input: UpdatePrefix) -> Result<i64, AppErr> {
    let (mut billing, _) = ctx.settings::<BillingSettings>().await?;
    billing.invoice_prefix = input.prefix;
    ctx.save_settings(&billing, input.version).await
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("app.migrations")))
        .plugin(SettingsPlugin::new())
        .run()
        .await
}
```

读取 `GET /api/settings/billing` 后保留返回的 `version`。例如首次读取版本为 0，向 `PUT /api/settings/prefix` 提交 `{"prefix":"INV","version":0}`。成功后用新版本继续编辑。重复提交旧版本会冲突，先重新读取再决定是否覆盖。

### 合入迁移

已有业务迁移时，用 `SeaOrmPlugin::new().migrate::<Migrator>(lock)` 代替 `with_auto_migrate`。默认会合并插件声明和业务迁移。只有显式关闭自动聚合时，才需要自己把插件迁移加入列表。下例直接依赖 `kxed-core`、`kxed-plugins` 和 `serde`，演示手动登记默认设置表。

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
    let db = SeaOrmPlugin::new()
        .migrate::<Migrator>(MigrationLock::new("app"))
        .without_plugin_migrations();
    (db, SettingsPlugin::new())
}

async fn read_trial_days(ctx: AppCtx) -> Result<u32, AppErr> {
    let (billing, _version) = ctx.settings::<Billing>().await?;
    Ok(billing.trial_days)
}
```

## 修改设置与处理冲突

### 设置组演进、乐观锁与审计日志

首次读取未保存的组会得到 `T::default()` 和版本 0。保存时把读取到的版本原样传给 `ctx.save_settings(&value, version)`，成功返回下一版本。整组 JSON 超过 65535 字节会返回 422 `settings_too_large`。

例如两位管理员都读到版本 7。第一位提交后版本变为 8，第二位仍用版本 7 保存会收到 409 `settings_version_conflict`。保留本地输入，重新加载版本 8，合并要保留的变化后再提交。直接替换版本号重发旧表单可能覆盖刚保存的值。

| 变更 | 读写行为 |
| --- | --- |
| 给设置组增加顶层字段 | 旧记录缺少的顶层字段取默认值 |
| 删除或重命名顶层字段 | 仅保留顶层未知 JSON 键，不做递归合并。重命名还需自行迁移旧值 |
| 嵌套结构体增删或重命名字段 | 为嵌套类型加上 `#[serde(default)]`（或在字段上加默认值），或先迁移旧数据。嵌套对象解析失败时，读取按该字段的默认值回退并告警，保存会返回 422 `settings_nested_decode_failed`（指明失败的键名）并保留原版本。带 `#[serde(default)]` 时删去的子键不会自动保留，改名或需保留旧子键须先迁移或显式承接；数组与动态映射（如 `Vec`、`HashMap`）按整字段整体替换 |
| 同一程序把两个类型声明成同名设置组 | `config check` 和启动都会报错。参见[派生宏](../../macros/README.md) |

开启 `SettingsPlugin::new().with_audit_log()` 后，插件会一并声明审计表迁移。上面的手动迁移示例关闭了自动聚合，需自行加入 `audit::history_migrations()`。成功保存会在同一事务写入 `kxed_audit_log`，记录组名、新版本和变化的字段名，省略字段值。详见[审计变更历史](../../../docs/reference/AUDIT.md#变更历史)。

### Fly 设置页

`settings-fly` 导出 `SettingsPage<T>`。从主包使用下面的 `Panel` 时，同时启用 `settings` 和 `livecell-fly` 即可。页面按字段类型显示开关、数字框或文本输入框，`Option<T>` 可留空。

把快速接入的 `BillingSettings` 挂到应用已有的运维面板，随后按 [fly-tenant 的做法](../../../examples/fly-tenant/src/ops.rs)调用 `register` 注册面板。

<!-- 不编译：沿用快速接入的 BillingSettings，需应用提供 Fly 面板与上下文 -->
```rust,ignore
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::settings::SettingsPage;
use kxed::prelude::*;

fn billing_panel(panel: Panel, app: AppCtx) -> Panel {
    let billing = SettingsPage::<BillingSettings>::new(app);
    let gate = billing.clone();
    panel.authorized_page(
        "/settings/billing",
        "计费规则",
        move || billing.clone(),
        move |viewer| gate.allows(viewer),
    )
}
```

导航、页面加载和保存都通过 `Authorizer` 检查 `Settings::Action::"ManageSettings"`。策略中授权此动作，或在克隆页面前用 `with_action` 指定已有动作。无权限访问返回 403。

页面保留开始编辑时的版本，跨节点重挂后仍用该版本保存。冲突时保留输入并提示「重新加载」。字段标签和帮助文本可用 `label_key` 和 `help_key` 翻译。

## 配置

| 配置键 | 默认值 | 含义 |
|---|---:|---|
| `settings.refresh_interval` | `5s` | 后台重读 `kxed_settings` 表的等待间隔，范围 `10ms..=10m` |

## 运行期边界与错误码

### N>1 的一致性

启动时读取设置，之后按 `settings.refresh_interval` 刷新。保存成功或发生 409 冲突时，本节点立即重读。重读失败则继续使用上次成功的快照。排查跨节点差异时，用同一组名分别读取版本号，确认两端连接同一数据库并且刷新成功。[功能开关](FEATURES.md)也使用这个刷新周期。

### 错误状态码映射

| `SettingsError` 变体 | HTTP 状态码与错误码 | 重试与处置建议 |
|---|---|---|
| 版本号不匹配 | 409 `settings_version_conflict` | `Settled`：重新调用 `ctx.settings::<T>()` 读取最新值修改后再保存 |
| 嵌套对象无法按当前类型解析 | 422 `settings_nested_decode_failed` | `Settled`：错误信息指明解析失败的键名，原版本未被覆盖；为嵌套类型补 `#[serde(default)]` 或先迁移旧数据 |
| 数据库借池失败、读断连或锁冲突 | 503 `settings_unavailable` | `NotExecuted`：写入未生效，可直接重试 |
| 保存语句发出后连接中断 | 504 `settings_indeterminate` | `Indeterminate`：可能已落库，先重读核对版本与字段值，勿盲目原样重发 |
| 其他存储异常 | 500 `settings_failed` | 错误详情仅写服务端日志，响应体脱敏 |
