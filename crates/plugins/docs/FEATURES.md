# 功能开关与灰度发布

先用 `SettingsPlugin` 声明开关和默认比例。运行时可为指定用户、租户或全站覆盖默认值，覆盖记录保存在 `kxed_features`。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "settings",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

将 `SettingsPlugin::migrations()` 并入应用迁移，注册开关及其默认放量比例，即可在业务 Procedure 中调用 `ctx.features()?.is_active(name, scope)` 判定分支：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::settings::{FeatureRollout, SettingsPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[query(name = "checkout.flow", get = "/api/checkout/flow")]
pub async fn checkout_flow(ctx: &AppCtx) -> Result<&'static str, AppErr> {
    let who = ctx.require_identity().await?;
    let scope = format!("{}:{}", who.guard(), who.subject());
    if ctx.features()?.is_active("checkout-v2", &scope).await? {
        Ok("v2")
    } else {
        Ok("v1")
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let features = SettingsPlugin::new()
        .with_feature("checkout-v2", FeatureRollout::percent(10))
        .with_feature("dark-theme", FeatureRollout::all());

    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(features)
        .run()
        .await
}
```

迁移写法见[运行时设置](SETTINGS.md)。

## 计算开关状态

### 判定优先级与稳定哈希分桶

调用 `ctx.features()?.is_active(name, scope).await?` 按以下三层优先级返回首个命中的结论（未声明的开关名返 500 `feature_not_registered`，空 `scope` 返 400 `feature_invalid_scope`）：

1. **特定主体覆盖**：数据库中针对该 `(feature, scope)` 写入的强制开启/关闭记录。
2. **全局覆盖**：数据库中不带 `--scope` 写入的整站强制开启/关闭记录。
3. **代码默认放量**：`FeatureRollout::all()` 全开、`none()` 全关、`percent(p)` 按 `blake3(name, 0x00, scope)` 前 8 字节对 100 取余，当桶号 `< p` 时开启。把比例从 `10` 调大到 `30` 时已命中的用户保持开启不抖动，且不同开关名之间分桶互不关联。

### 路由门禁中间件

原生 HTTP 路由组可直接挂载 `require_feature("billing-v2")`：已登录请求自动以 `<guard>:<subject>` 作为 `scope` 判定（匿名请求只看全局覆盖与全开/全关），未命中时返回 404 `feature_denied`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::routing::get;
use kxed_plugins::settings::require_feature;

fn routes() -> axum::Router {
    axum::Router::new().route("/billing/v2", get(|| async { "v2" }).layer(require_feature("billing-v2")))
}
```

### 覆盖与命令

无需改代码重新发版，直接通过内建 CLI 命令（或代码中的 `Features::enable`、`disable`、`reset`）为白名单客户定向开通或紧急熔断功能：

| CLI 命令 | 作用 |
| --- | --- |
| `./app feature enable <FEATURE> [--scope <SCOPE>]` | 强制打开某开关（指定 `--scope user:42` 仅对该主体生效，不带则全局打开） |
| `./app feature disable <FEATURE> [--scope <SCOPE>]` | 强制关闭某开关（优先级高于代码灰度比例，用于线上紧急止损） |
| `./app feature reset <FEATURE> [--scope <SCOPE>]` | 删除该条动态覆盖，恢复按代码声明比例判定（破坏性命令，非交互终端带 `--force`） |

容量上限与操作审计：覆盖表最多容纳 `MAX_OVERRIDES`（10,000）条记录（多实例通过 `kxed_features_write_lock` 串行校验容量，满表新增返 409 `feature_overrides_exhausted`）。链式调用 `SettingsPlugin::new().with_audit_log()` 可将每次启停与重置操作在同一事务内记入 `kxed_audit_log`（见 [审计变更历史](../../../docs/reference/AUDIT.md#变更历史)）。

### Fly 功能开关管理页

启用 `settings-fly` 或同时启用 `settings` 和 `livecell-fly`，通过 `Panel::authorized_page` 挂载 `FeaturesPage`。

- **运维门禁**：与 `SettingsPage` 共用 `Operators` 判定（校验当前租户与 `role_of` 角色），导航裁剪与页面写入均独立校验。
- **分组卡片布局**：页面按 `FeatureMeta::with_category("统一登录")` 设置的分类分组，一组一张卡片；组按组内第一个开关的出现顺序排列，未设置分类的开关归入最后的「其他」组。每个开关左侧是开关控件（当前全量开启时为开），右侧是名称、原始键徽章与说明；点开关立即全局强制开启或关闭。
- **放量与生效态**：每个开关下方一行显示状态徽章与说明。跟随默认放量时按默认值显示「默认：全量开启」（绿）、「默认：全量关闭」（灰）或「默认：按 N% 放量」（蓝）；被全局覆盖时显示「强制开启」（蓝）或「强制关闭」（橙），说明为「已全局强制覆盖」。「恢复默认放量」按钮在跟随默认时禁用，可用时点击先弹出确认，确认后立即生效。声明了范围覆写的开关在同一行另有「范围覆写」入口。
- **在线管理与审计联动**：列出全部已声明开关及其默认放量（`Features::list`），支持按全局或指定 `scope` 强制开启、关闭与恢复默认；写入时自动将当前登录运维账号绑定为审计 `Actor`，配合 `SettingsPlugin::with_audit_log()` 在同一事务写入 `kxed_audit_log`。登记了业务名称的开关默认在名称旁显示次要色的原始键；`FeatureMeta::with_hidden_key()` 可隐藏键，键仍放在名称的悬停提示里。挂载示例见 [Fly 教程](../../livecell/docs/FLY-GUIDE.md#侧栏多应用切换器与运维管理页)。

## 配置

开关和设置组共用 [settings.refresh_interval](SETTINGS.md#配置)。本进程写入后立即刷新，其他实例在下次成功读取时生效。

## 运行期边界与错误码

### N>1 的一致性

数据库不可达时保留上次成功的快照。若多实例结果不同，检查版本、`scope` 和最近一次刷新。存储不可用返回 503 `feature_unavailable`，其他存储错误返回 500 `feature_failed`。
