# kxed-plugin-features

`kxed-plugin-features` 是官方功能开关 plugin（对应 Laravel Pennant）。开关名与没有覆盖时的放量写在代码里，运维用命令按 scope 强制打开或关闭，覆盖存进 `SeaOrmPlugin` 业务库的 `kxed_features` 表，N>1 的每个进程读同一张表。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-features = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", features = ["postgres", "migration"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。用 facade 时启用 `kxed` 的 `features` feature，经 `kxed::plugins::features` 使用，prelude 引入 `ctx.features()`。

## 接入

在 `SeaOrmPlugin` 之后注册 `FeaturesPlugin`，把 `FeaturesPlugin::migrations()` 并进应用的 Migrator：

```rust
use kxed_plugin_features::{FeatureRollout, FeaturesPlugin};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        FeaturesPlugin::migrations()
    }
}

fn plugins() -> (SeaOrmPlugin, FeaturesPlugin) {
    let database = SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app"));
    let features = FeaturesPlugin::new()
        .with_feature("billing-v2", FeatureRollout::percent(10))
        .with_feature("new-search", FeatureRollout::none());
    (database, features)
}
```

服务进程启动时读一次覆盖表，表不存在时启动失败，报错指向 `FeaturesPlugin::migrations()`。命令进程不读表，`migrate up` 照常可用。

## 判定

`ctx.features()?` 返回 `Features`（`AppCtxFeatures`），`is_active(name, scope).await?` 按下面的顺序取第一个有的结论：

1. 这个开关在这个 scope 上的覆盖。
2. 这个开关的全局覆盖（命令不带 `--scope` 写下的那一行）。
3. `with_feature` 声明的放量：`FeatureRollout::all()` 打开，`none()` 关闭，`percent(p)` 在 scope 的桶号小于 `p` 时打开。

scope 是应用选定的放量对象，写成 `user:42`、`tenant:acme` 这样的字符串，1 到 `MAX_SCOPE_BYTES`（255）字节，空串返回 400 `feature_invalid_scope`。桶号由开关名与 scope 一起算出：`blake3(name, 0x00, scope)` 前 8 字节的小端整数对 100 取余。同一个 scope 在每个进程、每次部署里落在同一个桶，放量从 10 调到 20 时原来打开的 scope 保持打开；开关名参与计算，同一个用户在两个 10% 的开关上互不相关。

没有声明的名字返回 500 `feature_not_registered`，是代码错误；名字只用 `[a-z0-9_.-]`，1 到 `MAX_FEATURE_NAME_BYTES`（64）字节，不合规或重复的声明由 `config check` 预检与启动以同一条配置错误拒绝，`percent` 超过 100 同样。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_features::AppCtxFeatures;

async fn search(ctx: AppCtx, user: u64) -> Result<&'static str, AppErr> {
    let scope = format!("user:{user}");
    if ctx.features()?.is_active("new-search", &scope).await? {
        return Ok("new");
    }
    Ok("classic")
}
```

## 路由 layer

`require_feature(name)` 返回 `RequireFeature`，开关对当前请求关闭时回 404 `feature_denied`。响应体带这个 code，客户端能与未匹配路由的 404 区分，所以它不隐藏路由是否存在：

```rust
use axum::routing::get;
use kxed_plugin_features::require_feature;

fn routes() -> axum::Router {
    axum::Router::new().route("/billing/v2", get(|| async { "v2" }).layer(require_feature("billing-v2")))
}
```

登录请求的 scope 是 primary guard 身份的 `<guard>:<subject>`（如 `user:42`），handler 里按身份判定时写同一个字符串，两处结论才一致。匿名请求没有 scope，只看全局覆盖与 `all`、`none`，百分比放量对匿名请求关闭。认证存储不可用导致身份缺席时回 503，与 `ctx.require_identity()` 相同。按租户等其他对象放量时在 handler 里调用 `is_active`。

## 覆盖与命令

| 命令 | 作用 |
| --- | --- |
| `./app feature enable <FEATURE> [--scope <SCOPE>]` | 写入强制打开的覆盖，输出 `{feature, scope, active}` |
| `./app feature disable <FEATURE> [--scope <SCOPE>]` | 写入强制关闭的覆盖，优先于声明的放量，可作紧急关闭 |
| `./app feature reset <FEATURE> [--scope <SCOPE>]` | 删除这一条覆盖，回到声明的放量，输出 `{feature, scope, removed}`；`removed` 表示覆盖原来是否存在。破坏性命令，终端上确认一次，非终端带 `--force` |

handler 与 Task 里用 `Features::enable(name, scope)` 与 `disable(name, scope)` 写同样的覆盖，用 `Features::reset(name, scope)` 删除，`scope` 为 `None` 时是全局覆盖。写入是按主键 `(feature, scope)` 的 upsert，删除按同一主键，重发都安全；本进程写完立即重读，读到自己的写入。

覆盖写下后一直有效，直到 `reset` 删除它。不带 `--scope` 的 `reset` 只删全局覆盖，各 scope 的覆盖仍然生效，要逐个带 `--scope` 删除。放量调整写进代码并发布，命令用于紧急关闭、给个别 scope 开通与撤销这些覆盖。命令拒绝没有声明的名字与内存 SQLite 库（命令进程写的是自己的表，以 503 拒绝），名字不合规或 scope 越界时以 64 退出。

覆盖表至多 `MAX_OVERRIDES`（10000）行，满了以后新 scope 的写入返回 409 `feature_overrides_exhausted`，已有的行照常改写；超出这个数的行（绕过命令直接写库）按主键序截掉，每个进程截在同一处。

## N>1 的一致性

服务进程在启动时读一次覆盖表，之后由受管任务 `features-refresh` 每 `features.refresh_interval` 整表重读，不经 Event：一处写下的覆盖，其他进程在一个间隔加一次查询的耗时内读到。声明的放量来自同一份代码，桶号与进程无关，所以每个进程对同一个 scope 给出同一结论。

重读失败时进程保留上一份快照继续判定，开始失败与恢复各写一条日志；这段时间内它对新写下的覆盖还是旧结论，数据库恢复后的下一次重读追平。停机时进行中的重读立即放弃，不等它返回：数据库被黑洞或冻结时查询可能一直挂着，等它会耗尽停机预算，`SeaOrmPlugin` 关池时也等不到这条连接归还。滚动发布时新旧版本声明的放量不同，两版进程对同一 scope 的结论在发布完成前可以不同。

## Config

| key | default | contract |
|---|---:|---|
| `features.refresh_interval` | `5s` | `10ms..=10m`，humantime 时长；服务进程重读覆盖表的间隔，也是覆盖在其他进程生效的最长延迟 |

环境变量写 `KXED__FEATURES__REFRESH_INTERVAL`。未知键在 section 解析期报错。

## 错误

`FeaturesError` 实现 `CallFailure` 并转成 `AppErr`，状态码与 code 见 [SPEC 3.2 节的错误映射表](../../docs/SPEC.md#32-官方插件和请求-pipeline)。数据库不可达是 503 `feature_unavailable`（`NotExecuted`），其余存储错误 500 `feature_failed`，响应体固定，原文只写日志。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-features --open` 生成。
