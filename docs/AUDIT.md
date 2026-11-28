# 审计字段

kxed 为业务实体表与框架内部表提供统一的 9 个标准审计列、异步调用链操作者（`Actor`）自动传播、`kxed_audit_log` 逐次变更历史以及软删除过期清理能力。在 [Procedure](PROCEDURE.md)、HTTP handler、Task 或 Fly 资源中读写标有 `#[kxed::audit]` 的实体时，框架自动填入操作者与 UTC 微秒时间戳，业务函数无需层层透传当前用户参数。

```mermaid
flowchart LR
    in1["HTTP / WS / Livecell<br/>当前登录身份或 system"] --> scope["调用链 current_actor()"]
    in2["Task / dispatch<br/>自动继承提交方 Actor"] --> scope
    in3["Cron / Event / Resident<br/>内置保留操作者"] --> scope
    scope --> over["可选 within_actor 临时覆盖"]
    over --> cols["#[kxed::audit] 自动维护 9 个审计列"]
    over --> hist["#[kxed::audit(history)] 同事务写 kxed_audit_log"]
```

## 标准 9 列与方言映射

标上 `#[kxed::audit]` 的 SeaORM 实体自动注入以下 9 列（建表 DDL 也可直接调用 `kxed_core::audit::audit_column_definitions(dialect, kind)` 生成）：

| 列名 | 数据库类型与空值约束 | 业务语义 |
| --- | --- | --- |
| `created_at` | UTC 微秒时刻，非空 | 记录首次插入时刻 |
| `created_by_id` / `created_by_type` | 统一 actor id / `VARCHAR(32)`（默认 `''`） | 创建者主键（无登录用户写零值）与身份来源类型 |
| `updated_at` | UTC 微秒时刻，非空 | 最近一次业务更新时刻 |
| `updated_by_id` / `updated_by_type` | 统一 actor id / `VARCHAR(32)`（默认 `''`） | 最近一次修改者主键与身份来源类型 |
| `deleted_at` | UTC 微秒时刻，可空 | 软删除时刻；`NULL` 代表正常可见行 |
| `deleted_by_id` / `deleted_by_type` | 统一 actor id（可空） / `VARCHAR(32)`（可空） | 执行软删除的操作者主键与类型 |

时刻列在 PostgreSQL 下映射为 `TIMESTAMPTZ(6)`，MySQL 下为按 UTC 存储的 `DATETIME(6)`，SQLite 下为带 `+00:00` 的规范 RFC 3339 文本（可直接参与等值比较与游标分页）。

## actor id 类型

通过 `audit.actor_id_type` 将全应用的审计主键列对齐到用户表主键类型，以便直接联表查询：

| `audit.actor_id_type` | PostgreSQL | MySQL | SQLite | 无用户零值 | 合法的认证 `subject` 格式 |
| --- | --- | --- | --- | --- | --- |
| `bigint`（默认） | `BIGINT` | `BIGINT` | `INTEGER` | `0` | 规范十进制正整数（如 `"42"`；拒绝 `"0"`、`"+42"`、`"042"`） |
| `uuid` | `UUID` | `BINARY(16)` | `BLOB` | nil UUID | 小写连字符非 nil UUID |
| `varchar` | `VARCHAR(n)` | `VARCHAR(n)` | `TEXT` | `''` | 长度在 `1..=audit.actor_id_length` 字节内的非空串 |

> [!IMPORTANT]
> 零值专用于表达「无登录用户」，因此真实用户的 `subject` 若为零值或格式不合法，写入数据库时会直接报错拒绝，绝不静默降级写零值；非法的 `audit.*` 配置在插件启动前即拦截。

## 操作者（`Actor`）传播规则

`kxed::audit::Actor` 由 `(actor_type, actor_id)` 构成。各运行入口默认自动建立如下操作者作用域：

| 运行入口 | 默认 `*_by_type` 与 `*_by_id` | 传播说明 |
| --- | --- | --- |
| HTTP handler、中间件、流式响应体与 WebSocket 连接 | 请求 primary guard 名 + 登录 `subject`（未登录为 `system` + 零值） | 认证中间件晚于外层作用域解析出身份后，后续写库仍可自动读到 |
| Livecell 组件事件、上传与跨节点转发 | 页面 viewer 的 guard + `subject`（匿名页面为 `system`） | 取页面自身身份，不误用底层 `/_livecell` 传输通道的 guard |
| `Task`、`Map` / `MapReduce` 与 `#[dispatch]` | 继承调用 `submit` 或分发函数时的 `current_actor()` | 持久队列落盘保存、跨节点随帧携带（幂等去重命中时保留首次提交者；Task 内可调 `ctx.actor()`） |
| `Cron` / 调度器 / 过期清理 / `Event` / `Resident` | 分别固定为保留名 `cron`、`scheduler`、`janitor`、`event`、`resident`（ID 为零值） | 这 6 个保留名（含 `system`）禁止用作认证 guard 名；业务 TCP/UDP 无身份，固定为 `system` |

手工读取或覆盖操作者使用四个辅助函数：`current_actor()` 读取当前操作者；`within_actor(Actor::new("webhook", "stripe"), fut)`（或 `Actor::anonymous("guest")`）在异步块内临时指定操作者（例如在 Event 或 Resident 内还原载荷携带的发起人）；自行调用 `tokio::spawn` 派生协程时须包一层 `within_current_actor(fut)` 延续上下文。

业务表与内置存储统一按当前 `Actor` 落盘：SeaORM `#[kxed::audit]` 实体拦截 `ActiveModel` 写入并将删除改为 `audit::soft_delete`（批量写用 `insert_many_stamped` / `update_many_stamped`，物理删用 `force_delete`，见 [SeaORM 审计实体](../crates/plugins/docs/SEAORM.md#审计实体)）；Fly 资源（`SeaOrmStore::with_audit`）、SQL/Redis Task 存储与 `SqlAuthStore` 均遵循同一套软删除与操作者印记规则。

## 变更历史

9 个标准审计列仅记录最后一次修改人；若业务合规要求留存每一次修改的前后值对比，将实体宏改为 `#[kxed::audit(history)]` 即可在同事务内向 `kxed_audit_log` 追加变更记录：

<!-- 不编译：示意开启逐次变更历史、脱敏敏感字段并按主键查询审计日志 -->
```rust,ignore
use kxed::plugins::seaorm::audit;

#[kxed::audit(history)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "contracts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub amount: i64,
    #[audit(redact)]
    pub bank_account: String,
}

// 普通实体查历史用 audit::history；带 #[tenant] 的多租户实体必须用 audit::history_in（混用编译报错）：
let entries = audit::history::<Entity>(ctx.db()?.as_ref(), contract_id).await?;
```

启用变更历史前，在应用 `Migrator::migrations()` 最前面依次加入 `audit::history_migrations()`（建表）与可选的 `audit::append_only_migrations()`（在 PostgreSQL / MySQL / SQLite 上装防篡改触发器拦截 `UPDATE`/`DELETE`，TiDB 请收回数据库账号对应写权限，见 [只追加的审计表](../crates/plugins/docs/SEAORM.md#只追加的审计表)）。

`kxed_audit_log` 表结构与记录规则速查：

| 字段 | 存储内容与边界约束 |
| --- | --- |
| `kind` | `"entity"`（实体行变更）、`"record"`（`audit::record` 自定义业务审计）、`"auth"`（`AuthPlugin::with_audit_log()` 异步写入的登录/签发/吊销事件，见 [认证事件](../crates/plugins/docs/AUTH.md#认证事件)） |
| `subject` / `subject_id` | 表名（或业务实体名）与主键文本（复合主键存 JSON 数组，超 255 字符写库报错并整事务回滚） |
| `tenant_id` | `#[tenant]` 实体的租户 ID（非多租户实体存空串，读回为 `None`） |
| `action` | 实体变更为 `update`、`delete`（软删除）、`restore`、`force_delete`；自定义记录为调用方传入动作名 |
| `changes` | JSON `{"before": {..}, "after": {..}, "redacted": [..]}`：`update` 仅记录值发生变化的业务列（无变化不写日志），`delete`/`force_delete` 在 `before` 保存整行，标 `#[audit(redact)]` 与 `Encrypted<T>` 列自动隐去明密文仅记列名 |
| `actor_type` / `actor_id` / `created_at` | 操作者类型、ID 文本（无 ID 读回为 `None`）与应用 UTC 微秒时刻 |

- **事务原子性与批量更新边界**：单行 `model.update`、`save`、`tenant::update_in`、`lock_version::update_checked`、`soft_delete`、`restore`、`force_delete` 以及批量记历史的 `audit::update_many_recorded::<E>(db, update, cond)` 均在同一事务（或 savepoint）内原子写日志；而 `update_many_stamped`、`Entity::update` 等底层批量构建器不经过单行钩子，不写 `kxed_audit_log`（直接调 `ActiveModelTrait::update(m, db)` 虽写日志但在连接池上分句提交，请调固有方法）。
- **官方插件内置审计开关**：`SettingsPlugin::with_audit_log()`（记 `kxed_settings` 变更字段名，不含值）、`FeaturesPlugin::with_audit_log()`（记 `kxed_features` 开关与作用域）与 `FlyDatabaseAccountPlugin::with_export_audit()`（记 `fly_export` 导出条件）开启后会在启动时校验 `kxed_audit_log` 表存在性，前两者同事务提交，导出在流末尾落库。

## 定期清理软删除行

软删除记录默认保留在原业务表中。需要定期物理清除过期已删数据时，声明一个调用 `audit::prune_deleted::<E>(db, older_than, batch_size)` 的后台 `Task` 并挂载 `App::cron`：

<!-- 不编译：示意每天凌晨 3 点按每批 1000 行清理软删除满 30 天的记录 -->
```rust,ignore
use kxed::plugins::seaorm::audit;
use kxed::prelude::*;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct PruneNotes;

#[task]
impl NormalTask for PruneNotes {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let retention = Duration::from_secs(30 * 86_400);
        let pruned = audit::prune_deleted::<note::Entity>(&ctx.db()?, retention, 1000).await?;
        tracing::info!(pruned, "pruned soft-deleted notes");
        Ok(())
    }
}

App::new().cron("0 0 3 * * *", PruneNotes);
```

- **短事务分批防锁表**：按主键升序每批独立事务删除至多 `batch_size` 行（仅删 `deleted_at < audit::now() - older_than` 的行，且 `DELETE` 语句二次核对条件，不会误删中途被 `restore` 恢复的行；中途失败时已提交批次保留，下次重跑继续推进）。
- **多租户与手工触发**：`prune_deleted` 跨全表清理所有租户过期行；若只需清理指定租户，请改调 `audit::force_delete` 并传入 `Entity::tenant_condition(&ctx)?`。需命令行手动触发时可按 [运维命令教程](guide/09-commands.md#写一条命令) 封装一条子命令。
