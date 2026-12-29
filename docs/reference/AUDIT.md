# 审计字段与变更历史

[参考手册](README.md)

`#[kxed::audit]` 自动填写操作者和 UTC 微秒时间戳。要保留每次变更，使用 `#[kxed::audit(history)]`，并先创建 `kxed_audit_log` 表。

| 要解决的问题 | 入口 |
| --- | --- |
| 谁创建、修改或删除了这行数据 | [标准审计列](#标准-9-列与方言映射) · [操作者来源](#操作者actor传播规则) |
| 一次修改前后有哪些字段不同 | [实体变更历史](#变更历史) |
| 记录一次审批决定，关联订单与请求 | [业务审计](#记录业务操作) |
| 按动作、时间或请求编号查记录 | [查询和翻页](#查询和翻页) · [Fly 审计页](../../crates/livecell/docs/FLY.md#操作审计日志页) |
| 业务表与审计表使用同一套命名前缀 | [指定审计表和存储](#指定审计表和存储) |
| 清理保留期以外的业务记录 | [清理软删除行](#定期清理软删除行) |

## 标准 9 列与方言映射

标上 `#[kxed::audit]` 的 SeaORM 实体自动注入以下 9 列（建表 DDL 也可直接调用 `kxed_core::audit::audit_column_definitions(dialect, kind)` 生成）：

| 列名 | 数据库类型与空值约束 | 业务语义 |
| --- | --- | --- |
| `created_at` | UTC 微秒时刻，非空 | 记录首次插入时刻 |
| `created_by_id` / `created_by_type` | 统一 actor id / `VARCHAR(64)`（默认 `''`） | 创建者主键（无登录用户写零值）与身份来源类型 |
| `updated_at` | UTC 微秒时刻，非空 | 最近一次业务更新时刻 |
| `updated_by_id` / `updated_by_type` | 统一 actor id / `VARCHAR(64)`（默认 `''`） | 最近一次修改者主键与身份来源类型 |
| `deleted_at` | UTC 微秒时刻，可空 | 软删除时刻；`NULL` 代表正常可见行 |
| `deleted_by_id` / `deleted_by_type` | 统一 actor id（可空） / `VARCHAR(64)`（可空） | 执行软删除的操作者主键与类型 |

时刻列在 PostgreSQL 下映射为 `TIMESTAMPTZ(6)`，MySQL 下为按 UTC 存储的 `DATETIME(6)`，SQLite 下为带 `+00:00` 的规范 RFC 3339 文本（可直接参与等值比较与游标分页）。

使用 SeaORM 迁移时，从 `kxed::audit` 选择建列函数。`columns` 生成默认列定义，`columns_with_default_comments` 带默认说明，`columns_with_comments` 接收按列名返回可选注释的回调。MySQL 和 TiDB 会生成列注释，SQLite 和 PostgreSQL 在这一步忽略它。

业务表需要可空创建/更新人、自定义 `*_by_type` 宽度或去掉时间列 `DEFAULT` 时，通过 `AuditSchemaOptions` 传入 `columns_with_options`、`columns_with_default_comments_and_options` 或 `columns_with_comments_and_options`。

| `AuditSchemaOptions` 构建方法 | 默认值 | 生效行为 |
| --- | --- | --- |
| `with_nullable_actors(bool)` | `false` | 设为 `true` 时 `created_by_*` 与 `updated_by_*` 为 `NULL` 且不设 `DEFAULT` |
| `with_actor_type_len(u32)` | `64` | 设置三列 `*_by_type` 的 `VARCHAR(n)` 宽度，接受 `1..=255` |
| `with_timestamp_defaults(bool)` | `true` | 设为 `false` 时 `created_at` 与 `updated_at` 仅保留 `NOT NULL`，不附带 `DEFAULT` |

在游标、乐观锁或查询条件中复用时间时，用 `truncate_micros` 对齐数据库精度。`format_rfc3339_utc` 与 `parse_rfc3339` 处理时间文本，`from_unix_secs` 和 `from_unix_micros` 分别接收秒和微秒。见 [SeaORM 时间精度](../../crates/plugins/docs/SEAORM.md#时间精度)。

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

用 `current_actor()` 读取当前操作者。需要临时指定操作者时，先用 `Actor::new("webhook", "42")?` 或 `Actor::anonymous("guest")?` 构造，再调用 `within_actor(actor, fut).await`。派生协程时在父任务里调用 `tokio::spawn(within_current_actor(fut))`，让新协程继承该作用域。手工指定的 ID 同样要符合 `audit.actor_id_type`。

`Actor::from_identity` 保留当前主体以及可用的 `impersonator` 和 `credential_id`。使用授权上下文时，`Actor::from_principal_with_context` 还能保留 `on_behalf_of`。标准九列只记录操作者类型和 ID。需要追踪代操作关系时，检查具体写入方的审计载荷。审计身份本身不授予业务权限。

业务表与内置存储统一按当前 `Actor` 落盘：SeaORM `#[kxed::audit]` 实体拦截 `ActiveModel` 写入并将删除改为 `audit::soft_delete`（批量写用 `insert_many_stamped` / `update_many_stamped`，物理删用 `force_delete`，见 [SeaORM 审计实体](../../crates/plugins/docs/SEAORM.md#审计实体)）；Fly 资源（`SeaOrmStore::with_audit`）、SQL/Redis Task 存储与 `SqlAuthStore` 均遵循同一套软删除与操作者印记规则。

## 变更历史

标准九列保留创建、最近修改和软删除信息。要追踪每次修改的前后值，给实体加 `#[kxed::audit(history)]` 并使用带历史的写入方法。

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

启用 `seaorm-migration` 后，在应用 `Migrator::migrations()` 中依次加入 `audit::history_migrations()` 和可选的 `audit::append_only_migrations()`。前者建表，后者在 PostgreSQL、MySQL 和 SQLite 安装触发器拦截更新和删除。TiDB 的权限要求见[只追加的审计表](../../crates/plugins/docs/SEAORM.md#只追加的审计表)。

`kxed_audit_log` 表结构与记录规则速查：

| 字段 | 存储内容与边界约束 |
| --- | --- |
| `kind` | `"entity"`（实体行变更）、`"record"`（`audit::record` 自定义业务审计）、`"auth"`（`AuthPlugin::with_audit_log()` 异步写入的登录/签发/吊销事件，见 [认证事件](../../crates/plugins/docs/AUTH.md#认证事件)）、`"denied"`（Fly 资源提交被授权拒绝，见 [越权提交留痕](../../crates/livecell/docs/FLY.md#越权提交留痕)） |
| `subject` / `subject_id` | 表名（或业务实体名）与主键文本（复合主键存 JSON 数组，超 255 字符写库报错并整事务回滚） |
| `tenant_id` | `#[tenant]` 实体的租户 ID（非多租户实体存空串，读回为 `None`） |
| `action` | 实体变更为 `update`、`delete`（软删除）、`restore`、`force_delete`；自定义记录为调用方传入动作名 |
| `changes` | JSON `{"before": {..}, "after": {..}, "redacted": [..]}`：`update` 仅记录值发生变化的业务列（无变化不写日志），`delete`/`force_delete` 在 `before` 保存整行，标 `#[audit(redact)]` 与 `Encrypted<T>` 列自动隐去明密文仅记列名 |
| `actor_type` / `actor_id` / `created_at` | 操作者类型、ID 文本（无 ID 读回为 `None`）与应用 UTC 微秒时刻 |

- 单行 `model.update`、`save`、`tenant::update_in`、`lock_version::update_checked`、`soft_delete`、`restore`、`force_delete` 通过同一事务或保存点写入历史。直接调用 `ActiveModelTrait::update(m, db)` 时，连接池上的语句可能分开提交，优先调用实体的固有方法。
- 批量记录历史用 `audit::update_many_recorded::<E>(db, update, cond)`。`update_many_stamped` 只更新审计列，`Entity::update` 等底层构建器不经过单行钩子。
- 普通实体用 `history::<E>(db, id)`，带 `#[tenant]` 的实体用 `history_in::<E>(tenant, db, id)`，后者按当前租户过滤。

## 记录业务操作

例如记录一次订单审批，用 `audit::record_with_subject(txn, "orders", "42", "approve", payload).await?`。`txn` 传入业务事务，审批与日志一起提交或回滚。没有具体对象 ID 时用 `audit::record(txn, "orders", "export", payload)`。

`entity` 取 1 至 64 字节，`action` 取 1 至 32 字节，`subject_id` 至多 255 字节，超出返回 `DbErr::Custom`。`payload` 原样进入 `changes`，只传需要保存的字段。例如 `{"request_id":"req-42","result":"approved"}`。实体上的脱敏标注不会替业务 JSON 删掉凭据或敏感字段。

下列插件在启动时检查审计表。

- `SettingsPlugin::with_audit_log()` 在同一事务中记录设置变更的字段名、功能开关和作用域，不记录设置值。
- `FlyDatabaseAccountPlugin::with_export_audit()` 在导出结束时写入 `fly_export` 和导出条件。

## 查询和翻页

`audit::records(db, "orders")` 读取该对象的业务审计记录，新的在前。需要跨对象查询、翻页或按请求排查时，用 `AuditLogStore::query(AuditLogQuery)`。按日志主键读详情用 `find_by_id`。

| 查询目标 | 条件与结果 |
| --- | --- |
| 定位具体业务动作 | `subjects`、`actions`、`actors` 各自在数组内取任一匹配。指定 `tenant_id` 限定租户。`search` 匹配对象名中的文本或完整的记录 ID |
| 还原某次请求 | `request_id` 精确匹配 `changes.request_id`。写入时未包含该字段的记录无法用这个条件找到 |
| 按业务载荷筛选 | `payload_filters` 中各条件同时满足。`AuditPayloadFilter::eq("after.status", "paid")` 按点分路径查值，`is_in` 匹配多个值。需要兼容缺字段或空值的旧记录时用 `eq_or_missing` 或 `in_or_missing` |
| 按时段分页 | `created_from` 含起点，`created_to` 不含终点。按时间排序时用 `AuditLogCursor::CreatedAt { created_at, id }`，按 ID 排序时用 `AuditLogCursor::Id(id)`。保持筛选和排序不变，将本页末条位置传给下一页 |

`order` 优先于 `order_by_created_at_desc`，`cursor` 优先于 `before_id`。界面展示可注册 `AuditLogPresenter`，批量解析记录和操作者名称，或用 `AuditLogExtraColumn` 从 `changes` 取出业务结果。动作显示名先匹配对象和动作，再调用动态解析器，最后取通用动作名。详见 [Fly 审计页](../../crates/livecell/docs/FLY.md#操作审计日志页)。

## 指定审计表和存储

`AuditTables::with_prefix("corp")?` 对应 `corp_audit_log`。使用自定义表时，按相同配置完成以下步骤。

1. 用 `history_migrations_with` 建表，需要只追加时再使用 `append_only_migrations_with`。
2. 业务写入用 `record_with` 或 `record_with_subject_to`，读取用 `records_with`、`history_with` 或 `history_in_with`。未传表配置的独立函数仍指向默认表。
3. 给 `SqlAuditLogStore::new(db, tables)` 指定相同的表。Fly 的 `with_audit_tables` 或 `with_audit_table_prefix` 设置审计页的数据来源，也可以通过 `with_audit_log_store` 注入自己的存储。
4. 在测试库里写入一条带对象 ID 和请求编号的记录，再按请求编号查询并打开详情。如果列表为空，先核对写入方、迁移和查询方是否使用同一张表，再检查租户与时间条件。见[自定义前缀和存储测试](../../crates/plugins/src/livecell/fly/audit_log/tests.rs)。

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
- **多租户与手工触发**：`prune_deleted` 跨全表清理所有租户过期行；若只需清理指定租户，请改调 `audit::force_delete` 并传入 `Entity::tenant_condition(&ctx)?`。需命令行手动触发时可按 [运维命令教程](../guide/04-commands.md#写一条命令) 封装一条子命令。
