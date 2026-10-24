# kxed-plugin-settings

`kxed-plugin-settings` 是官方运行期设置 plugin（对应 Laravel 生态的 spatie/laravel-settings）。设置组是代码里声明的结构体，运营在运行中改它的取值，整组带版本存进 `SeaOrmPlugin` 业务库的 `kxed_settings` 表，N>1 的每个进程读同一张表。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-settings = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", features = ["postgres", "migration"] }
serde = { version = "1", features = ["derive"] }
```

依赖的写法见[仓库 README 快速开始](../../README.md#快速开始)。用 facade 时启用 `kxed` 的 `settings` feature，经 `kxed::plugins::settings` 使用，prelude 引入 `ctx.settings()` 与 `ctx.save_settings()`；同时启用 `livecell-fly` 时另有 Fly 设置页 `SettingsPage`。

## 接入

在 `SeaOrmPlugin` 之后注册 `SettingsPlugin`，把 `SettingsPlugin::migrations()` 并进应用的 Migrator：

```rust
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_plugin_settings::SettingsPlugin;

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SettingsPlugin::migrations()
    }
}

fn plugins() -> (SeaOrmPlugin, SettingsPlugin) {
    (SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app")), SettingsPlugin::new())
}
```

服务进程启动时读一次设置表，表不存在时启动失败，报错指向 `SettingsPlugin::migrations()`。命令进程不读表，第一次读取时才读，`migrate up` 照常可用。

## 设置组

一个设置组是一个结构体，写 `#[derive(SettingsGroup, Serialize, Deserialize, Default)]`。组名缺省是结构体名的 snake_case，`#[settings(name = "..", label = "..")]` 改写，字段上的写法与可编辑的类型见 [kxed-plugin-settings-macros](macros/README.md)。同一个 binary 里两个派生类型用了同一个组名时，`config check` 预检与启动都以配置错误失败，不让两段代码互相覆盖同一行。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_settings::{AppCtxSettings, SettingsGroup};
use serde::{Deserialize, Serialize};

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(label = "Billing")]
struct Billing {
    #[settings(label = "Trial days")]
    trial_days: u32,
    invoice_prefix: String,
}

async fn trial_days(ctx: AppCtx) -> Result<u32, AppErr> {
    let (billing, _version) = ctx.settings::<Billing>().await?;
    Ok(billing.trial_days)
}

async fn set_prefix(ctx: AppCtx, prefix: String) -> Result<i64, AppErr> {
    let (mut billing, version) = ctx.settings::<Billing>().await?;
    billing.invoice_prefix = prefix;
    ctx.save_settings(&billing, version).await
}
```

`ctx.settings::<T>().await?`（`AppCtxSettings`）返回整组取值与版本：没有保存过的组返回 `T::default()` 与版本 0；存储里缺的字段（代码新加的字段）取 `Default` 的值，某个字段的存储值解析不成该字段的类型时（例如代码改了字段类型），只有这个字段读 `Default` 的值并按字段写一条 warn，其余字段照旧读存储值，版本照旧，下一次保存写入这个字段当前的取值。

保存把新值叠在这一版本的存储值上：`T` 不认识的键（字段删除或改名之前写下的）原样留在存储里，换回旧代码时仍读得到。

`ctx.save_settings(&value, version).await?` 以读到的版本为条件写入整组，返回新版本（每次保存加 1）。期间别处已经保存过这一组时返回 409 `settings_version_conflict`，存储不变：调用方重新读取、在新值上修改后再保存。两个首次保存（版本 0）并发时只有一个成功，另一个同样是 409。整组序列化后超过 `MAX_SETTINGS_BYTES`（65535）字节时返回 422 `settings_too_large`，不写入。

## Fly 设置页

`fly` feature（facade 的 `settings` 加 `livecell-fly`）提供 `SettingsPage<T>`：一个设置组一页，按 `#[derive(SettingsGroup)]` 生成的字段渲染表单，`bool` 是开关，整数与小数是数字框，`String` 是文本框，`Option` 字段可以留空。构造与 Fly 运维页相同，在应用自己的 plugin 里取得并交给一个 `Panel`：

<!-- 不编译：接在 docs/FLY.md「队列页与死信页」的 OpsPanel 的 start 里，accounts、operators、role_of 与 runtime 同那里 -->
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

可运行的完整接线是 [fly-tenant](../../examples/fly-tenant/README.md) 的 `examples/fly-tenant/src/ops.rs`：根路径运维 Panel 上的订单设置页，`plugins/livecell/engine/e2e/fly-settings.test.mjs` 在真实 Chrome 里覆盖保存、冲突提示与 403。

- 页面只对运维开放：调用者当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。其他人打开得到 403 结果页；保存前重读角色，失去角色后本页被摘除。`role_of` 返回错误时首屏是带 `Retry-After` 的 503，保存时提交区上方提示保存失败。经 `Panel::authorized_page` 注册并把 `SettingsPage::allows` 交给它时，导航条目只对运维显示：非运维看不到条目，直接打开地址仍是 403；`role_of` 返回错误时 `allows` 也返回错误，整个 Panel 页回可重试的 503，不把条目静默藏起来。用 `Panel::page` 注册时条目跟随 Panel 的 `PanelAccess`，非运维也能看到。
- 每次 mount 读取当前值与版本，保存时带这个版本。别人在此期间保存过时，提交区上方显示冲突提示与「重新加载」，表单保留输入，再保存仍是冲突，重新加载后才在对方的值上修改。保存时连接中断（504 `settings_indeterminate`）同样提示重新加载核对，版本保持不变。数字填不成整数或数字时错误落在该字段下方。
- 标题、字段标签与说明默认原样显示 derive 上的字面文案；写 `label_key`、`help_key`（见 [kxed-plugin-settings-macros](macros/README.md)）时按页面语言从应用目录取文案，保存成功的提示里的组名同样翻译。侧栏条目的名字由注册时的 `label` 决定，按语言显示写 `Label::new(|page| ..)`，见 [FLY 的 Panel](../../docs/FLY.md#panel)。
- 保存成功后页面以新版本为基准，同一页可以连续保存；`#[settings(skip)]` 的字段保持存储里的原值。第一次输入时页面把开始编辑时的版本记进字段 store，它随 store 快照一起跨进程重挂：重挂后读到的版本与记下的不同，说明别人在此期间保存过，页面显示冲突提示，恢复的未保存输入不会覆盖对方。

## N>1 的一致性

服务进程在启动时读一次设置表，之后由受管任务 `settings-refresh` 每 `settings.refresh_interval` 整表重读，不经 Event：一处保存的值，其他进程在一个间隔加一次查询的耗时内读到。本进程保存后立即重读，读到自己的写入；保存冲突时同样先重读，随后的 `ctx.settings()` 就是赢下的那一次写入。

读取看的是本进程的快照，别的进程刚保存的值可能还没读到；这时带旧版本保存得到 409，不会覆盖对方。重读失败时进程保留上一份快照，开始失败与恢复各写一条日志，数据库恢复后的下一次重读追平。收到停机信号时 `settings-refresh` 丢下还没返回的那次重读直接结束：库不回包时这条查询没有尽头，退出不能被它拖到托管任务期限。

## Config

| key | default | contract |
|---|---:|---|
| `settings.refresh_interval` | `5s` | `10ms..=10m`，humantime 时长；服务进程重读设置表的间隔，也是保存的值在其他进程生效的最长延迟 |

环境变量写 `KXED__SETTINGS__REFRESH_INTERVAL`。未知键在 section 解析期报错。

## 错误

`SettingsError` 实现 `CallFailure` 并转成 `AppErr`，状态码与 code 见 [SPEC 3.2 节的错误映射表](../../docs/SPEC.md#32-官方插件和请求-pipeline)。版本冲突是 409 `settings_version_conflict`（`Settled`），取不到连接、读取时断连，或语句被锁等待、死锁、序列化冲突拒绝是 503 `settings_unavailable`（`NotExecuted`，语句没有生效，可以重发）。保存的语句发出后断连是 504 `settings_indeterminate`（`Indeterminate`）：这次保存可能已经写入，原样重发会对自己的写入报 409，所以先 `ctx.settings::<T>()` 重读，版本已前进且取值是自己保存的就算成功，否则在新值上再改。其余存储错误 500 `settings_failed`，响应体固定，原文只写日志。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-settings --open` 生成。
