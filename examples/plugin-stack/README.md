# plugin-stack

围绕团队笔记服务演示直接依赖六个独立官方插件（Security、Session、Auth、Cache、Redis、SeaORM）的工程组织方式，涵盖多环境配置切换、审计乐观锁业务表、按账户限流与自定义运维命令。

## 核心看点

- 不经全量 facade，直接按需启用 `kxed-plugins` 的 `security`、`session-redis`、`auth`、`cache`、`redis`、`seaorm-sqlite`、`seaorm-postgres` 与 `seaorm-migration` 等 feature 组合。
- 多环境零代码分叉：`local` 环境默认使用进程内有界 Moka 会话/缓存与内存 SQLite；切到 `KXED_ENV=external` 即改走共享 Redis 与主从 PostgreSQL。
- `AuthPlugin` 核验 HS256 JWT 并把声明映射为请求 `Identity`（示例按 `metadata("role")` 拦截管理接口，多租户或细粒度 RBAC/ABAC 可直接在 `AuthPlugin` 上挂接内置 Cedar 策略，见 [认证与授权](../../crates/plugins/docs/AUTH.md)）。
- `notes` 表同时启用九列审计与 `lock_version` 乐观锁（见 [审计实体](../../crates/plugins/docs/SEAORM.md#审计实体)、[业务表迁移](../../crates/plugins/docs/SEAORM.md#业务表迁移) 与 [乐观锁](../../crates/plugins/docs/SEAORM.md#乐观锁)），导出接口挂载声明式账户级限流（见 [handler 内按主体限流](../../crates/plugins/docs/SECURITY.md#handler-内按主体限流)）。
- `#[derive(Command)]` 定义离线运维命令 `notes touch <id>`，将后台任务写入共享存储后交由在线服务进程执行，见 [运维命令教程](../../docs/guide/04-commands.md)。

## 本地运行

默认 `local` 环境无需外部基础设施，在仓库根目录一键启动并监听 `127.0.0.1:18080`：

```bash
cargo run --locked -p kxed-example-plugin-stack
```

切到 `KXED_ENV=external` 对接外部 PostgreSQL（含 `reporting` 只读连接）与 Redis 时，显式注入连接串与密钥：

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

## 验证请求

另开终端，先验证公开路由、Cookie 会话累加、缓存读写、双库探活以及本机演示 JWT 签发与 RBAC 鉴权：

```bash
curl --fail http://127.0.0.1:18080/; echo
curl --fail -c /tmp/kxed-plugin-stack.cookie http://127.0.0.1:18080/session; echo
curl --fail -b /tmp/kxed-plugin-stack.cookie http://127.0.0.1:18080/session; echo
curl --fail -X PUT -H 'content-type: application/json' -d '{"value":"cached profile"}' http://127.0.0.1:18080/cache/alice; echo
curl --fail http://127.0.0.1:18080/database
TOKEN="$(curl --silent --fail -X POST http://127.0.0.1:18080/token | jq -r .access_token)"
curl --fail -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private; echo
curl --fail -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private/admin; echo
```

接着在已持有 `TOKEN` 的终端依次验证审计笔记创建、查询、Task 异步触碰（支持 `Idempotency-Key`，见 [幂等键请求头](../../docs/HTTP.md#幂等键请求头) 与 [提交与读取结果的错误](../../docs/guide/10-tasks.md#提交与读取结果的错误)）、乐观锁更新、事务批量导入及导出限流：

```bash
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" -H 'content-type: application/json' \
  -d '{"title":"release plan"}' http://127.0.0.1:18080/private/notes; echo
curl --fail -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private/notes/1; echo
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private/notes/1/touch; echo
curl --fail -X PUT -H "authorization: Bearer ${TOKEN}" -H 'content-type: application/json' \
  -d '{"title":"release plan v2","lock_version":1}' http://127.0.0.1:18080/private/notes/1; echo
curl --fail -X POST -H "authorization: Bearer ${TOKEN}" -H 'content-type: application/json' \
  -d '{"titles":["agenda","minutes"]}' http://127.0.0.1:18080/private/notes/import; echo
curl --fail -i -X POST -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private/notes/export | head -n 1
```

| 路由入口 | 声明方式 | 状态码与关键语义 |
| --- | --- | --- |
| `POST /private/notes` | `#[mutation(name = "notes.create", status = 201)]` | `201`；按登录主体自动填充 `created_*` 与 `updated_*` 审计列 |
| `GET /private/notes/{id}` | `#[query(name = "notes.show")]` | `200`；读取未软删除记录及当前 `lock_version` |
| `PUT /private/notes/{id}` | `#[mutation(name = "notes.update")]` | `200`；核对 `lock_version`，版本落后返回 409 `database_version_conflict` |
| `POST /private/notes/import` | `#[mutation(name = "notes.import", status = 201)]` | `201`；单事务批量写入 1..=100 条，任一条非法整批回滚 |
| `POST /private/notes/export` | `#[mutation(name = "notes.export", status = 202, rate_limit = EXPORT_QUOTA)]` | `202`；按账户限额（容量 2、每分钟补 1），超限回 429 与 `Retry-After` |
| `POST /private/notes/{id}/touch` | HTTP 路由投递 `TouchNote` Task | `200`；跨进程异步更新记录并保持发起用户审计身份 |

执行自定义运维命令、集成测试与 PostgreSQL 多副本并发迁移轮次（容器准备见 [本地测试服务](../../CONTRIBUTING.md#本地测试服务)）：

```bash
cargo run --locked -p kxed-example-plugin-stack -- notes touch 1
cargo test --locked -p kxed-example-plugin-stack
cargo xtask services rounds --sql pg --only plugin-stack
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/lib.rs](src/lib.rs)、[src/main.rs](src/main.rs) | 组装六个官方 plugin、基础路由与多环境配置加载 |
| [src/settings.rs](src/settings.rs) | 应用配置段 `StackConfig` |
| [src/handlers.rs](src/handlers.rs)、[src/cache_usage.rs](src/cache_usage.rs) | 会话计数、缓存读写、双库探针、演示签发接口与固定窗口限额 |
| [src/notes/mod.rs](src/notes/mod.rs)、[src/notes/edit.rs](src/notes/edit.rs) | 审计实体定义、增查改 procedure、乐观锁检查与事务批量导入 |
| [src/notes/export.rs](src/notes/export.rs)、[src/notes/touch.rs](src/notes/touch.rs) | 声明式限流导出 procedure、`TouchNote` Task 与 `notes touch` 命令 |
| [tests/integration/](tests/integration) | 覆盖配置叠加、RBAC、乐观锁冲突、批量回滚、限流与运维命令的集成测试 |
