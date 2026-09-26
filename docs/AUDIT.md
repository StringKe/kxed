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

时刻列在 PostgreSQL 是 `TIMESTAMPTZ(6)`，MySQL 是 UTC 写入的 `DATETIME(6)`，SQLite 是 RFC 3339 文本；SQLite 由数据库时钟生成的值精确到毫秒。`kxed_core::audit::audit_column_definitions(dialect, kind)` 生成三种方言的建表定义。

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

认证记录表的审计写入规则见 [认证合同](AUTH.md#存储与生命周期)。

`current_actor()` 返回当前异步调用链的操作者。`within_request(context, future)` 让 future 内读取该请求 primary guard 的身份；认证 middleware 晚于作用域建立写入身份，读取时仍能看到。`as_actor(actor, future)` 在 future 内改用指定操作者。`tokio::spawn` 出去的任务不继承作用域，需要先用 `with_current_actor(future)` 包装。

框架入口建立的作用域：

| 入口 | 操作者 |
| --- | --- |
| HTTP handler 与 HTTP pipeline 内的 middleware | 请求 primary guard 的身份，未登录时 `system` |
| WebSocket handler 整个连接期间 | 升级请求 primary guard 的身份，未登录时 `system` |
| Livecell 组件回调、上传 handler 与跨节点转发的 owner 侧处理 | 页面 viewer 所属 guard 与 subject，匿名 viewer 时 `system`；不取 `/_livecell` 请求的 primary guard |
| Event handler | `event`，事件不携带发布者 |
| Resident 的 `activate`、`handle`、`tick`、`deactivate` | `resident`，调用方身份不进入实体 task |
| 认证记录过期清理 | `janitor` |
| 业务 TCP、UDP handler | `system`，连接没有身份 |

需要记录真实发起人的 Event 或 Resident 写入，把发起人放进事件或调用内容，由 handler 用 `as_actor` 声明。
