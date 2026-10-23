# 审计字段

kxed 的业务表与框架内部表使用同一组审计列，记录每行由谁、何时创建、最后修改和软删除。操作者来自当前请求的认证身份、调用方显式声明的类型或框架内部操作者，不需要业务代码逐条填写。

## 列

| 列 | 类型 | 语义 |
| --- | --- | --- |
| `created_at` | 时刻，UTC，微秒 | 行首次写入时刻，非空 |
| `created_by_id` | 统一 actor id 类型 | 创建者主键；没有登录用户时为零值 |
| `created_by_type` | `VARCHAR(32)`，默认 `''` | guard 名、调用方声明的类型或内部操作者名 |
| `updated_at` | 时刻，UTC，微秒 | 最后一次业务修改时刻，非空 |
| `updated_by_id` | 统一 actor id 类型 | 最后修改者主键，没有登录用户时为零值 |
| `updated_by_type` | `VARCHAR(32)`，默认 `''` | 同 `created_by_type` |
| `deleted_at` | 时刻，可空 | 软删除时刻；`NULL` 表示可见 |
| `deleted_by_id` | 统一 actor id 类型，可空 | 软删除者主键 |
| `deleted_by_type` | `VARCHAR(32)`，可空 | 软删除者类型 |

时刻列在 PostgreSQL 是 `TIMESTAMPTZ(6)`，MySQL 是 UTC 写入的 `DATETIME(6)`，SQLite 是 RFC 3339 文本；SQLite 由数据库时钟生成的值精确到毫秒，文本编码与 SQLx 绑定 `DateTime<Utc>` 一致（整秒不带小数部分），读回值可直接用于等值与 keyset 条件。`kxed_core::audit::audit_column_definitions(dialect, kind)` 生成三种方言的建表定义。

## actor id 类型

`audit.actor_id_type` 为全应用选一种 id 列类型，应与用户表主键一致，审计列才能直接关联用户表。

| 配置 | PostgreSQL | MySQL | SQLite | 零值 | 可接受的 subject |
| --- | --- | --- | --- | --- | --- |
| `bigint`（默认） | `BIGINT` | `BIGINT` | `INTEGER` | `0` | 规范十进制正整数，如 `42` |
| `uuid` | `UUID` | `BINARY(16)` | `BLOB` | nil uuid | 小写带连字符的非 nil uuid |
| `varchar` | `VARCHAR(n)` | `VARCHAR(n)` | `TEXT` | `''` | 1..=`audit.actor_id_length` bytes |

零值只表示没有登录用户，因此 subject `0`、nil uuid 与空串都不被接受；`042`、`+42` 这类非规范写法同样拒绝，保证一个 id 值只对应一个 subject。认证身份的 subject 无法转换时写库报错，不静默写零值。配置不合法时 `RuntimeConfig` 在任何 plugin 启动前失败。

## 操作者

`kxed::audit::Actor` 由 `actor_type` 与可选 id 组成：

| 来源 | `*_by_type` | `*_by_id` |
| --- | --- | --- |
| 请求内 primary guard 的身份 | guard 名 | subject 转换后的值 |
| `Actor::new(type, id)` 显式声明 | 声明的类型 | id 转换后的值 |
| `Actor::anonymous(type)` 显式声明 | 声明的类型 | 零值 |
| 没有登录用户且未声明 | `system` | 零值 |

框架自身的写入使用保留的内部操作者，它们不能作 guard 名：

| 名字 | 场景 |
| --- | --- |
| `system` | 没有登录用户也没有声明的写入 |
| `cron` | Cron 触发的 occurrence |
| `scheduler` | Task 领取、释放等调度写入 |
| `janitor` | 过期记录清理 |
| `event` | Event handler |
| `resident` | Resident 回调 |

`current_actor()` 返回当前异步调用链的操作者。`within_request(context, future)` 让 future 内读取该请求 primary guard 的身份；认证 middleware 晚于作用域建立写入身份，读取时仍能看到。`within_actor(actor, future)` 在 future 内改用指定操作者。`tokio::spawn` 出去的任务不继承作用域，需要先用 `within_current_actor(future)` 包装。

框架入口建立的作用域：

| 入口 | 操作者 |
| --- | --- |
| HTTP handler、HTTP pipeline 内的 middleware 与 handler 返回的流式响应体 | 请求 primary guard 的身份，未登录时 `system` |
| WebSocket handler 整个连接期间 | 升级请求 primary guard 的身份，未登录时 `system` |
| Livecell 组件回调、上传 handler 与跨节点转发的 owner 侧处理 | 页面 viewer 所属 guard 与 subject，匿名 viewer 时 `system`；不取 `/_livecell` 请求的 primary guard |
| Event handler | `event`，事件不携带发布者 |
| Resident 的 `activate`、`handle`、`tick`、`deactivate` | `resident`，调用方身份不进入实体 task |
| Task handler、Map 与 MapReduce 的子任务、mapper、reducer | 提交者，即 `submit` 调用时的 `current_actor()`；持久模式写入 Task 记录，跨进程执行随帧携带，handler 内可用 `ctx.actor()` 读取 |
| `#[dispatch]` 函数 | 调用方，即调用时的 `current_actor()`；跨进程执行随信封携带并在执行侧恢复，本机执行在同一操作者的作用域内运行 |
| Cron occurrence 的 handler | `cron` |
| Task 调度循环（领取、释放、Cron 推进） | `scheduler` |
| 认证记录与内存 Task 的过期清理 | `janitor` |
| 业务 TCP、UDP handler | `system`，连接没有身份 |

需要记录真实发起人的 Event 或 Resident 写入，把发起人放进事件或调用内容，由 handler 用 `within_actor` 声明。幂等 key 相同的重复提交复用首个 Task，操作者也是首个提交者。

## 写入

| 表 | 写入方 | 规则 |
| --- | --- | --- |
| 业务表 | SeaORM 实体上的 `#[audit]` | 宏注入 9 个字段；`ActiveModel` 的 insert、update 由 hook 按当前操作者写入，删除只经 `soft_delete` 或显式的 `force_delete`；批量写入用 `insert_many_stamped`、`update_many_stamped`。见 [SeaORM 插件](../plugins/seaorm/README.md#审计实体) |
| Fly 资源 | `SeaOrmStore::with_audit` | 创建、修改、删除按页面 viewer 写入，删除改为软删除，读取只返回未删除的行。见 [Fly](FLY.md#审计与软删除) |
| Task 与 Cron（SQL） | 存储层 | 提交写创建者，调度写 `scheduler`，结算复制创建者，取消写调用者；Cron 取消是软删除；启动时给缺列的旧表补列。见 [SQL 存储](../capabilities/task/STORAGE.md#审计列) |
| Task 与 Cron（Redis、Valkey） | 存储层 | 同一组规则写入记录的 `cb` 与 `a` 字段。见 [Redis 存储](../capabilities/task/REDIS.md#审计字段) |
| 认证记录 | `SqlAuthStore` | 撤销是软删除。见 [认证合同](AUTH.md#存储与生命周期) |

所有写入在操作者无法转换为配置的 actor id 类型时报错，不写零值。过期回收与 `force_delete` 是物理删除，不写审计列。

## 变更历史

审计列只保存最近一次的操作者。要逐次记录修改，在实体上写 `#[audit(history)]`：update 与删除各写一行 `kxed_audit_log`，`audit::history::<E>(db, id)` 按时间倒序读回这一行的全部记录（`AuditLogEntry`）。带 `#[tenant]` 的实体改用 `audit::history_in::<E>(&ctx, db, id)`，只返回当前租户的行，主键属于别的租户时是空表；两个入口用错实体都编译失败。

| 列 | 内容 |
| --- | --- |
| `kind` | `entity` 是实体变更；`auth` 是 `AuthPlugin::with_audit_log()` 写入的认证事件，两类记录按它区分 |
| `subject`、`subject_id` | 实体的表名与主键文本：单列主键是它的文本，复合主键是各列文本的 JSON 数组；`subject_id` 是 `VARCHAR(255)`，主键文本更长时写日志失败，整次写入回滚 |
| `tenant_id` | 带 `#[tenant]` 的实体是行的租户列文本，其余实体为空串，读回为 `None` |
| `action` | `update`、`delete`（软删除）、`restore`、`force_delete` |
| `changes` | JSON `{"before": {..}, "after": {..}, "redacted": [..]}` |
| `actor_type`、`actor_id` | 写入时的 `current_actor()`，没有 id 的操作者 `actor_id` 是空串，读回为 `None` |
| `created_at` | 应用时钟，与审计列同一精度 |

`update` 只记赋了新值且与旧行不同的业务列，九个审计列不进 `changes`，没有业务列变化的 update 不写行。`delete` 与 `force_delete` 在 `before` 里记删除前的整行业务列，`restore` 的 `changes` 为空。字段上写 `#[audit(redact)]` 的列只在 `redacted` 里出现列名，前后值都不落库，口令哈希、证件号这类列用它。字段类型是 `Encrypted<T>` 或 `Option<Encrypted<T>>` 的加密列不用写，同样只记列名：历史里的密文只有写入时的 key 解得开，`db rekey` 不改写历史，删掉旧 key 后就再也读不出。宏按字段类型名识别，经类型别名声明的加密列要写 `#[audit(redact)]`。

读旧行、写日志与业务语句在同一个事务里：传连接池时开一个事务，传事务（`ctx.transaction(..)` 的 `txn`）时开 savepoint。语句失败时日志一起回滚，例如租户 B 拿 A 的主键 `update` 得到 404、`update_checked` 版本冲突得到 409，都不留行；外层事务回滚时日志同样不留。这一点对 `model.update(db)`、`model.save(db)`（宏生成的同名固有方法）、`#[tenant]` 的 `update`、`save`、`update_checked`、`tenant::update_in`、`lock_version::update_checked` 与 `soft_delete`、`restore`、`force_delete` 成立。

不写历史的写法：`update_many_stamped`、`tenant::update_many_in`、`prune_deleted`，以及 `Entity::update(am).exec(db)`、`Entity::update(&ctx, am)?.exec(db)` 这类 SeaORM builder，它们不经过 `ActiveModelBehavior`。写成 `ActiveModelTrait::update(model, db)` 绕开了固有方法，仍写日志，但在连接池上各条语句分别提交。

建表经迁移：`audit::history_migrations()` 并进应用 `Migrator::migrations()` 的最前面，与业务表在同一把迁移锁下执行，见 [SeaORM 插件的变更历史](../plugins/seaorm/README.md#变更历史)。

认证事件的行由 `AuthPlugin::with_audit_log()` 写入：`subject` 是 guard 名，`subject_id` 是账户 id（用户名不存在的失败登录为空串），`tenant_id` 是登录或签发时的租户，`action` 是 `login`、`token_issued`、`login_failed`、`login_rate_limited`、`logout` 或 `revoke`，`changes` 记 `remember`、`device` 或撤销条数，`actor_type` 与 `actor_id` 是事件发生时的操作者；它们经异步队列写入，与认证记录的写入不在同一个事务里，见 [AUTH 认证事件](AUTH.md#认证事件)。

## 定期清理软删除行

软删除的业务行一直留在表里，`audit::prune_deleted::<E>(db, older_than, batch_size)` 按保留期物理删除它们（对应 Laravel 的 `model:prune`）。应用写一个 Task，用 `App::cron` 每天触发：

<!-- 不编译：note 是业务实体，需要 seaorm-* feature 与 #[audit] 实体 -->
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

它只命中 `deleted_at` 早于 `audit::now() - older_than` 的行，未删除的行（`deleted_at` 为 `NULL`）与保留期内删除的行都留下。删除按主键升序分批，每批至多 `batch_size` 行、一个事务，单个语句不长时间持锁；删除语句再带一次截止条件，取出主键之后被 `restore` 的行不会被删。返回值是删除总数，某一批失败时之前的批次已提交，重跑接着清。

清理不加租户条件，`#[tenant]` 实体的全部租户一起清理，与 `audit::force_delete` 同一口径；只清理一个租户时用 `force_delete` 并在条件里写 `Entity::tenant_condition(&ctx)?`。没有内置的 `db prune` 命令，需要手工触发时写一条调用它的应用命令，见 [写一条命令](guide/09-commands.md#写一条命令)。Cron 的写法与补跑策略见 [Cron 教程](guide/05-cron.md)。
