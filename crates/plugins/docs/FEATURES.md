# 功能开关与灰度发布

[官方插件](README.md)

先用 `SettingsPlugin` 声明开关和默认比例。运行时可为指定用户、租户或全站覆盖默认值，覆盖记录保存在 `kxed_features`。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "settings",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

在应用的 `config` 目录下新建 `database.toml`，写入 `url = "sqlite://features.sqlite?mode=rwc"`。`with_auto_migrate` 在服务启动时创建插件表。示例按登录身份决定结账流程，应用须接入[认证](AUTH.md)才能用真实用户测试，匿名调用会被拒绝。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::settings::{FeatureRollout, SettingsPlugin};
use kxed::prelude::*;

#[query(name = "checkout.flow", get = "/api/checkout/flow")]
pub async fn checkout_flow(ctx: &AppCtx) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    let scope = format!("{}:{}", who.guard(), who.subject());
    if ctx.features()?.is_active("checkout-v2", &scope).await? {
        Ok("v2".to_owned())
    } else {
        Ok("v1".to_owned())
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let features = SettingsPlugin::new()
        .with_feature("checkout-v2", FeatureRollout::percent(10))
        .with_feature("dark-theme", FeatureRollout::all());

    App::new()
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("app.migrations")))
        .plugin(features)
        .run()
        .await
}
```

有业务表时，按[运行时设置的迁移说明](SETTINGS.md#合入迁移)合并迁移。可用同一登录身份反复请求 `GET /api/checkout/flow`，调整该主体的覆盖记录后再比较 `v1` 与 `v2`。

## 计算开关状态

### 判定优先级与稳定哈希分桶

调用 `ctx.features()?.is_active(name, scope).await?` 返回首个匹配的结论。应用要为同一主体提供稳定的 `scope`，例如 `user:42`。未声明的开关返回 500 `feature_not_registered`。范围键为 1 到 321 字节，超出范围返回 400 `feature_invalid_scope`。

1. **特定主体覆盖**：数据库中针对该 `(feature, scope)` 写入的强制开启/关闭记录。
2. **全局覆盖**：数据库中不带 `--scope` 写入的整站强制开启/关闭记录。
3. **代码默认放量**：`FeatureRollout::all()` 全开、`none()` 全关、`percent(p)` 把 `blake3(name, 0x00, scope)` 前 8 字节按小端整数对 100 取余，当桶号 `< p` 时开启。把比例从 `10` 调大到 `30` 时已命中的用户保持开启不抖动，且不同开关名之间分桶互不关联。

### 路由门禁中间件

在 `SettingsPlugin` 声明 `billing-v2` 后，可给原生 HTTP 路由挂载 `require_feature("billing-v2")`。已登录请求自动以 `<guard>:<subject>` 作为 `scope` 判定。匿名请求只看全局覆盖与全开或全关。未命中时返回 404 `feature_denied`。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::http::{Router, get};
use kxed::plugins::settings::require_feature;

fn routes() -> Router {
    Router::new().route("/billing/v2", get(|| async { "v2" }).layer(require_feature("billing-v2")))
}
```

### 覆盖与命令

用内建命令维护覆盖记录。代码入口为 `Features::enable`、`disable` 和 `reset`。全局关闭后，显式开启过的主体仍会命中更高优先级的覆盖。需要全部关闭时，先核对 `Features::list` 返回的主体覆盖。

| CLI 命令 | 作用 |
| --- | --- |
| `./app feature enable <FEATURE> [--scope <SCOPE>]` | 强制打开某开关（指定 `--scope user:42` 仅对该主体生效，不带则全局打开） |
| `./app feature disable <FEATURE> [--scope <SCOPE>]` | 强制关闭某开关（优先级高于代码灰度比例，用于线上紧急关闭功能） |
| `./app feature reset <FEATURE> [--scope <SCOPE>]` | 删除对应层级的覆盖。重置某主体后先看全局覆盖，再按代码放量。非交互执行确认操作时带 `--force` |

覆盖表最多容纳 `MAX_OVERRIDES`（10,000）条记录（多实例通过 `kxed_features_write_lock` 串行校验容量，满表新增返 409 `feature_overrides_exhausted`）。链式调用 `SettingsPlugin::new().with_audit_log()` 可将每次启停与重置操作在同一事务内记入 `kxed_audit_log`（见 [审计变更历史](../../../docs/reference/AUDIT.md#变更历史)）。

### Fly 功能开关管理页

`settings-fly` 导出 `FeaturesPage`。从主包使用下例的 `Panel` 时，同时启用 `settings` 和 `livecell-fly` 即可。

用 `with_feature_meta` 指定业务名称、用途、分类和可覆盖范围。下面的开关默认只向部分用户开放，运维人员可针对指定主体调整。

<!-- 不编译：应用提供 Fly 面板和上下文，并把开关声明加入已有 SettingsPlugin -->
```rust,ignore
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::settings::{FeatureMeta, FeatureRollout, FeaturesPage, SettingsPlugin};
use kxed::prelude::*;

fn billing_feature(settings: SettingsPlugin) -> SettingsPlugin {
    settings.with_feature_meta(
        "billing-v2",
        FeatureRollout::percent(10),
        FeatureMeta::new("新版账单", "使用新版账单详情页")
            .with_category("计费")
            .with_hidden_key()
            .with_custom_scope_input(),
    )
}

fn feature_panel(panel: Panel, app: AppCtx) -> Panel {
    let page = FeaturesPage::new(app);
    let gate = page.clone();
    panel.authorized_page(
        "/features",
        "功能开关",
        move || page.clone(),
        move |viewer| gate.allows(viewer),
    )
}
```

- `with_category` 决定所属灰底分节区块，每个开关在区块内以白面板展示。分类按首次出现顺序排列，空白或未配置分类的开关放在最后的「其他」组。页面传入的元数据可以覆盖开关本身的分类。
- 每个开关行名称与说明在左、开关靠右，窄屏下文字换行、开关仍在右。
- 有业务名称时，`with_hidden_key` 将原始键移入名称的悬停提示。隐藏键只改变显示，命令、分桶和已保存的覆盖仍使用原键。
- 需要「范围覆写」入口时，用 `with_scope_options` 提供固定候选项，`with_scope_loader` 异步加载候选项，或 `with_custom_scope_input` 允许输入范围键。未声明时页面只提供全局管理。
- 导航和保存都通过 `Authorizer` 检查 `Features::Action::"ManageFeatures"`。可在克隆页面前用 `with_action` 指定已有动作。确认切换后，本节点刷新结果。开启 `with_audit_log()` 时，当前运维账号作为审计主体写入同一事务。参见[挂载示例](../../../docs/how-to/FLY-SSO.md#侧栏多应用切换器与运维管理页)。

## 配置

开关和设置组共用 [settings.refresh_interval](SETTINGS.md#配置)。本进程写入后立即刷新，其他实例在下次成功读取时生效。

## 运行期边界与错误码

### N>1 的一致性

数据库不可达时保留上次成功的快照。若多实例结果不同，检查版本、`scope` 和最近一次刷新。存储不可用返回 503 `feature_unavailable`，其他存储错误返回 500 `feature_failed`。
