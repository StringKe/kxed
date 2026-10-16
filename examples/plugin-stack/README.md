# 官方 Plugin 组合

这个单二进制 backend 使用 `kxed` 的 `App` 便利 facade，同时直接依赖和注册独立发布的官方 plugin packages：

- `SecurityPlugin` 提供 body limit、rate limit、CORS、WebSocket Origin 校验、CSRF 拒绝和 security headers。
- `SessionPlugin` 按 `session.backend` 选择有容量和按记录过期策略的 Moka memory store 或 Redis store，并提供 signed cookie。
- `AuthPlugin` 验证 JWT；Argon2 capacity 满时 fail fast，已接纳 CPU work 由 plugin 生命周期收口。`src/access.rs` 的 `GuardAccess` 把 JWT 的 `role` claim 作为角色，经 `with_access` 注册，`GET /private/admin` 用 `ctx.require_role("admin").await?` 判定。
- `AuthorizationPlugin` 使用 domain-aware RBAC 保护 `/private`。
- `CachePlugin` 按 `cache.backend` 选择有 byte capacity 和 expiry 的 Moka cache 或 Redis cache；`src/cache_usage.rs` 演示 `increment` 固定窗口限额与 `get_or_compute_json` 读穿，并带单元测试。
- `RedisPlugin` 总是注册，`redis.url` 非空时管理 Redis pool、reconnect、health probe 和 shutdown，为空时不提供连接池。
- `SeaOrmPlugin` 管理 SQLite 或 PostgreSQL connection pool、health probe 和 shutdown。

应用从 `kxed-plugin-auth`、`kxed-plugin-authz`、`kxed-plugin-cache`、`kxed-plugin-redis`、`kxed-plugin-seaorm`、`kxed-plugin-security` 和 `kxed-plugin-session` 导入类型。`kxed::plugins` 提供相同类型的便利 re-export，但不是组合这些 plugin 的前置条件；迁移实现上的 `#[async_trait]` 与其他示例和教程一样从 `kxed::plugins::seaorm::async_trait` 导入，所以 `kxed` 依赖打开了 `seaorm-sqlite` 与 `seaorm-migration`。插件组合在所有环境里相同，后端由配置决定：`session.backend` 与 `cache.backend` 缺省 `memory` 用进程内实现，external 环境显式写 `redis` 选 Redis（见下文 External resources），HTTP 业务 API 不分叉。`app` section 拒绝未知键，拼错的键在启动时报错。

该 example 是根 workspace member，依赖根 `Cargo.lock`，没有 nested workspace 或第二份 lockfile。

## 配置

`ConfigLoader` 从 `config/**/*.toml` 按文件路径建立 namespace。加载顺序是基础配置、`config/environments/{KXED_ENV}`、`.env`、`.env.{KXED_ENV}`、`KXED__...` process environment 和代码 override。示例用 `CARGO_MANIFEST_DIR` 固定配置根，因此可从仓库任意目录启动；这是仓库内示例专用的写法，部署到其他机器的应用不调用 `App::config`，框架按工作目录读取，或用 `KXED_CONFIG_DIR` 指定配置目录。

例如修改 HTTP bind：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:28080 \
  cargo run --locked -p kxed-example-plugin-stack
```

基础配置里没有 JWT secret，session cookie key 为空，缺少时 `AuthConfig` 与 `SessionConfig` 校验失败，应用拒绝启动。仓库内的演示 key 只放在 `config/environments/local` 与 `config/environments/test`；external 和任何自定义 `KXED_ENV`（例如 `production`、`staging`）都必须通过 secret-mounted TOML 或 process environment 提供独立高熵 key，不把 secret 写入 image。显式选择的环境必须有 `config/environments/{KXED_ENV}` 目录或 `.env.{KXED_ENV}` 文件，拼错的名字让启动失败；`config/environments/staging` 只放非 secret 的 `stack.toml`。

### Local resources

默认配置不设 `redis.url`，session 与 cache 落到进程内实现：`session.memory.max_entries` 与 `session.memory.max_anonymous_entries` 分池有界的 memory session，加 SQLite memory database，不需要外部服务。

### External resources

`KXED_ENV=external` 加载 `config/environments/external`：

- `database.toml` 定义 PostgreSQL pool、timeout 和 health boundary，空 URL 让启动失败；具名连接 `reporting` 指向报表只读库，同样要注入 URL，没有单独的报表库时注入主库的 URL。
- `redis.toml` 定义 Redis pool、command queue、reconnect 和 health boundary；注入 `redis.url`；`cache.toml` 把 cache 的 backend 写成 `redis`，session 的 backend 由下面的启动命令以 `KXED__SESSION__BACKEND=redis` 写入（external 目录下的 `session.toml` 按 secret 文件忽略，不进版本库）。

database、`app.key`（session cookie 密钥由它派生）和 JWT secret 是启动必需配置，Redis 地址决定 session 与 cache 是否共享。全部可直接使用 environment 注入：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__DATABASE__CONNECTIONS__REPORTING__URL="${REPORTING_DATABASE_URL:-$DATABASE_URL}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__SESSION__BACKEND=redis \
KXED__APP__KEY="${APP_KEY_BASE64:?APP_KEY_BASE64 is required}" \
KXED__AUTH__JWT__SECRET="${JWT_SECRET_BASE64:?JWT_SECRET_BASE64 is required}" \
  cargo run --locked -p kxed-example-plugin-stack
```

`auth.jwt.secret` 是单个 HS256 密钥的 base64，解码后至少 32 bytes；RS256 或密钥轮换改用 `auth.jwt.keys` 列表，两者只能设一个。也可以用 secret 管理设施把 `auth.toml` 挂载到 `config/environments/{KXED_ENV}/auth.toml`，`app.toml`（`key = ".."`）挂到同一目录。配置根在源码树内，`.gitignore` 因此忽略各环境目录下的 `app.toml`，以及 local 与 test 之外各环境目录下的 `auth.toml` 和 `session.toml`，挂载进来的 secret 不会被 `git add` 带入仓库。四个值都必须来自 secret 管理设施，`app.key` 是标准 base64，解码后至少 64 bytes，用 `openssl rand 64 | base64 | tr -d '\n'` 生成；显式写 `session.cookie.protection.key` 时 session 只用它。external 集成测试需要调用者提供真实 PostgreSQL 与 Redis，因此仓库测试只验证 external typed selection、关闭 demo issuer，以及 external 与自定义环境缺少 secret 时 fail closed。

## 运行

```bash
cargo run --locked -p kxed-example-plugin-stack
curl --fail http://127.0.0.1:18080/
curl --fail -c /tmp/kxed-plugin-stack.cookie http://127.0.0.1:18080/session
curl --fail -b /tmp/kxed-plugin-stack.cookie http://127.0.0.1:18080/session
curl --fail -X PUT \
  -H 'content-type: application/json' \
  -d '{"value":"cached profile"}' \
  http://127.0.0.1:18080/cache/alice
curl --fail http://127.0.0.1:18080/cache/alice
curl --fail http://127.0.0.1:18080/database
```

`POST /token` 是匿名的本机演示入口，用 `auth.jwt.secret` 签发固定身份（subject `1001`、tenant `example`、role `admin`，有效期 10 分钟）。`stack.demo_token_issuer` 默认关闭，只有 `config/environments/local` 与 `config/environments/test` 打开；其他 `KXED_ENV`（包括 external 与自定义环境）以及不含这两个 overlay 的配置目录对该路径返回 `404`。取得 token 后访问 RBAC 保护的 endpoint：

```bash
TOKEN="$(curl --silent --fail -X POST http://127.0.0.1:18080/token \
  | jq -r .access_token)"
curl --fail -H "authorization: Bearer ${TOKEN}" \
  http://127.0.0.1:18080/private
```

没有 token 的 `/private` 返回 `401`，有效演示 token 的 `GET /private` 通过 authentication 和 authorization；同一个 token 访问 `GET /private/admin` 返回 `admin`，角色来自 token 的 `role` claim。收到 SIGINT 或 SIGTERM 后，框架先 drain 和 shutdown plugin，再关闭 Fabric substrate。

## 审计业务表

`src/notes/` 用 `#[kxed_plugin_seaorm::audit]` 声明 `notes` 实体，实体带九个审计列，写入时自动记录操作者，规则见 [kxed-plugin-seaorm](../../plugins/seaorm/README.md#审计实体)。`SeaOrmPlugin::new().migrate::<notes::Migrator>(..)` 在发布连接之前执行 `sea_orm_migration` 的 `Migrator`，迁移用 `audit::columns` 建表，迁移失败即启动失败。多副本同时首次启动时只有取得迁移锁的会话建表，其余会话看到迁移已记录，各数据库的取锁方式见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。handler 对 SeaORM 与 session 的结果直接写 `?`，数据库或 session 存储暂时不可用时返回带 `Retry-After` 的 503，`DbErr` 与 session 错误原文不进响应，完整的状态码与 code 对照见 [HTTP 教程的路由与错误写法](../../docs/guide/02-http.md#路由与错误写法)。

| 路由 | 行为 |
|---|---|
| `POST /private/notes` | 在请求的操作者作用域内插入，created_* 与 updated_* 记为登录身份 |
| `GET /private/notes/{id}` | 返回未软删除的记录，含 `lock_version`、`created_by_type`、`created_by_id`、`updated_by_type`、`updated_by_id` |
| `PUT /private/notes/{id}` | 请求体 `{"title":..,"lock_version":..}` 带回读出时的版本，`src/notes/edit.rs` 用 `#[lock_version]` 生成的 `update_checked` 更新；期间别人改过时 409 `database_version_conflict`，不覆盖对方的修改 |
| `POST /private/notes/import` | 请求体 `{"titles":[..]}`，最多 100 条，在 `ctx.transaction(3, ..)` 里逐条校验并插入；任一条不合格时 400，同批已写入的行一起回滚，遇到死锁这类冲突时整批重放 |
| `POST /private/notes/{id}/touch` | 提交 `TouchNote` Task 并等待终态后返回记录；Task handler 以提交者为操作者更新，updated_* 仍是发起请求的用户 |
| `POST /private/notes/export` | 按账户限流的演示：`src/notes/export.rs` 用 `SecurityPlugin` 发布的 `RateLimiter` 按登录身份的 subject 计数，配额 `RateQuota::per_minute("notes-export", 1, 2)`（每分钟补 1 次、最多攒 2 次），放行回 `202`，超限回 429、code `rate_limited` 并带 `Retry-After` |

Security 层在认证之前运行，`security.rate_limit` 只能按来源或 `rate_limit_key` 计数；导出这类昂贵接口在 handler 里按账户再限一次，同一出口 IP 后面的不同账户各有额度。计数后端与 HTTP 层相同，由 `security.rate_limit.backend` 决定，规则见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

touch 接受可选的 `Idempotency-Key` 请求头（可见 ASCII，`IdempotencyKeyHeader` 按调用方加作用域前缀，格式与长度上限见 [教程的幂等键请求头](../../docs/guide/02-http.md#幂等键请求头)，非法时 400，与已有提交内容不同时 409）。接纳关闭、接纳超时与 Task 存储不可用返回带 `Retry-After` 的 503，这次提交确定没有写入。存储确认丢失（`CommitUnknown`）时 Task 可能已经接纳，返回不带 `Retry-After` 的 504，响应体 `{"error":"task_commit_unknown","message":"task commit outcome is unknown","task_id":"<TaskId>"}`。用原 `Idempotency-Key` 重提时存储按键返回已落盘的 Task，handler 照常等它的终态；原写入没有落盘时重提接纳一个新 Task。按 TaskId 在 Task 存储里查不到不是最终结论：确认未知的窗口内，SQLite group commit 中已经开始的批次会等落盘恢复后才提交。键已经落在某个 Task 上时，再次提交得到的 504 里的 `task_id` 只是这次提交的候选 id，永远查不到，原 Task 要用同键重提取回。不带键时不要盲目重发，否则可能执行两次。

操作者类型取身份所属 guard，演示 JWT 属于默认 guard `user`、subject 为 `1001`。实体 id 类型 `i64` 与默认的 `audit.actor_id_type = "bigint"` 同族。`tasks.execution.enabled = true` 让本进程执行 touch Task。local 模式使用 SQLite 内存库，`SeaOrmPlugin` 让它存活到 plugin 关闭，notes 表不受连接回收影响。

`notes` 实体同时写了 `#[kxed_plugin_seaorm::lock_version]`，表里的 `lock_version` 列 `NOT NULL DEFAULT 0`。编辑与 touch 都经 `update_checked` 写入并把版本加一，所以 touch 之后旧版本的编辑同样得到 409。`GET /database` 先 ping 主连接，再用 `ctx.db_of("reporting")?` ping 具名连接 `reporting`，两个都应答时返回两行 `ready`。乐观锁、事务重放与具名连接的完整规则见 [SeaORM plugin](../../plugins/seaorm/README.md#乐观锁)。

```bash
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" \
  -H 'content-type: application/json' \
  -d '{"title":"release plan"}' \
  http://127.0.0.1:18080/private/notes
curl --fail -H "authorization: Bearer ${TOKEN}" \
  http://127.0.0.1:18080/private/notes/1
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" \
  http://127.0.0.1:18080/private/notes/1/touch
curl --fail -X PUT -H "authorization: Bearer ${TOKEN}" \
  -H 'content-type: application/json' \
  -d '{"title":"release plan v2","lock_version":1}' \
  http://127.0.0.1:18080/private/notes/1
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" \
  -H 'content-type: application/json' \
  -d '{"titles":["agenda","minutes"]}' \
  http://127.0.0.1:18080/private/notes/import
```

## 运维命令

`src/notes/touch.rs` 用 `#[derive(Command)]` 声明 `notes touch <id>`，`main` 不解析命令行：不带参数时启动服务进程，带命令时执行命令后退出。

```bash
cargo run --locked -p kxed-example-plugin-stack -- notes touch 1
cargo run --locked -p kxed-example-plugin-stack -- --help
```

命令进程按同一份配置启动全部 plugin，但不领取 Task、不排程 Cron、不加入集群，`SeaOrmPlugin` 也不自动迁移（notes 表由服务进程启动时迁移，或先运行 `migrate up`；缺省的 `sqlite::memory:` 只在服务进程里，`migrate` 命令在它上面以 69 拒绝，要用命令迁移先把 `KXED__DATABASE__URL` 指向文件或共享库）。提交的 `TouchNote` 写进共享 Task 存储后输出 `note` 与 `task_id` 两行并停机，由服务进程执行。`<id>` 不是整数时退出 64，不启动 plugin。`src/settings.rs` 的 `StackConfig` 用 `#[derive(ConfigSection)]` 声明，编入 binary 就认领 `stack` 并在启动前校验，服务进程与命令进程都不用手动读它。命令的写法、内建命令与命令进程的结局见 [运维命令教程](../../docs/guide/09-commands.md)。

## 行为验证

```bash
cargo test --locked -p kxed-example-plugin-stack
cargo clippy --locked -p kxed-example-plugin-stack --all-targets -- -D warnings
KXED_TEST_PLUGIN_STACK_DATABASE_URL=postgres://... \
  cargo test --locked -p kxed-example-plugin-stack --test integration notes_schema -- --include-ignored
```

最后一条需要专用 PostgreSQL 库：它反复删除 `notes` 与 `seaql_migrations` 表并让 8 个连接同时执行 `notes::migrate`，证明多副本首次启动不会因建表竞争失败。

测试使用 `config/environments/test/stack.toml` 验证 environment overlay，通过 ephemeral HTTP listener 启动真实 App，并发送 wire request 验证 session cookie `1 -> 2`、cache PUT/GET、主连接与具名连接 `reporting` 的 ping、无 token `401`、JWT 签发和 RBAC private `200`、按 `role` claim 判定的 `/private/admin` `200`，以及 notes 审计列：创建后 created_* 与 updated_* 是登录用户，touch Task 完成后 updated_* 仍是该用户且 updated_at 前进，created_* 不变；两次编辑带同一个旧版本时后到的 409 `database_version_conflict`，记录保持先到的值；整批导入里有一条标题不合格时 400，同批先写入的行读不到；同一账户连续导出时前两次 `202`，额度补回之前回 429 `rate_limited` 并带 `Retry-After`，没有 token 时 `401`。

`commands` 测试用 `App::call` 在 test 配置上执行 `notes touch 1`，证明命令进程能启动整套 plugin、提交 Task 并停机；非整数 id 与拼错的命令退出 64，后者给出近似名建议。另一个行为测试检查官方 plugin readiness、zero-copy cache value、RBAC service、Argon2 work boundary 和 shutdown cleanup。测试不检查源代码文本，也不声称覆盖外部 PostgreSQL 或 Redis runtime。
