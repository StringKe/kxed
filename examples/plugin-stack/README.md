# 给笔记服务接入数据库与审计

用 Cookie 和 JWT 访问笔记服务，验证乐观锁、批量导入和导出限流。默认使用本机存储。

数据库用法见[关系数据库教程](../../docs/guide/05-database.md)和 [SeaORM 手册](../../crates/plugins/docs/SEAORM.md)。

## 启动

在仓库根目录启动 `local` 环境，监听 `127.0.0.1:18080`。默认主库和 `reporting` 连接都用进程内 SQLite。要在另一个进程里验证 `notes touch`，先用下列命令把主库及任务存储放进同一个临时文件。记下命令打印的目录，服务与命令行需要使用同一份数据。

```bash
demo_dir="$(mktemp -d)"
printf '演示目录 %s\n' "$demo_dir"
export KXED__DATABASE__URL="sqlite://$demo_dir/notes.sqlite?mode=rwc"
cargo run --locked -p kxed-example-plugin-stack
```

切到 `KXED_ENV=external` 对接外部 PostgreSQL 与 Redis 时，显式注入连接串与密钥。`reporting` 是报表连接，推荐提供只读账号。下面的命令在未指定报表库时复用主库连接串。运行时还需为共享缓存和 Task 存储启用相应的驱动。

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__DATABASE__CONNECTIONS__REPORTING__URL="${REPORTING_DATABASE_URL:-$DATABASE_URL}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__SESSION__BACKEND=redis \
KXED__APP__KEY="${APP_KEY_BASE64:?APP_KEY_BASE64 is required}" \
KXED__AUTH__JWT__SECRET="${JWT_SECRET_BASE64:?JWT_SECRET_BASE64 is required}" \
  cargo run --locked -p kxed-example-plugin-stack --features kxed-plugins/cache-redis,kxed/task-postgres
```

`local` 开启演示令牌签发，`external` 默认关闭，调用 `POST /token` 返回 404。外部环境需要从实际签发方取得与服务端约定一致的 JWT。以下验证使用本机配置。

## 验证

准备 jq 和另一个终端。把 `demo_dir` 设为服务启动时打印的目录。连续访问两次会话接口，再签发 JWT 验证管理员权限。

```bash
: "${demo_dir:?请把 demo_dir 设为服务终端打印的目录}"
curl --fail http://127.0.0.1:18080/; echo
curl --fail -c "$demo_dir/session.cookie" http://127.0.0.1:18080/session; echo
curl --fail -b "$demo_dir/session.cookie" http://127.0.0.1:18080/session; echo
curl --fail -X PUT -H 'content-type: application/json' -d '{"value":"cached profile"}' http://127.0.0.1:18080/cache/alice; echo
curl --fail http://127.0.0.1:18080/cache/alice; echo
curl --fail http://127.0.0.1:18080/database
curl -i http://127.0.0.1:18080/private
TOKEN="$(curl --silent --fail -X POST http://127.0.0.1:18080/token | jq -er .access_token)"
curl --fail -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private; echo
curl --fail -H "authorization: Bearer ${TOKEN}" http://127.0.0.1:18080/private/admin; echo
```

用同一份 Cookie 时，`visits` 应从 1 增至 2。缓存读回应与写入相同，数据库探测分别输出 `database ready` 和 `reporting ready`。未携带凭据访问 `/private` 返回 401。演示令牌有效期 10 分钟，过期后重新签发。

继续用这个终端创建笔记，提交后台更新，再取任务返回的新版本号修改标题。

```bash
base=http://127.0.0.1:18080/private/notes
auth="authorization: Bearer $TOKEN"
json='content-type: application/json'
id="$(curl -fsS -H "$auth" -H "$json" -d '{"title":"release plan"}' "$base" | jq -er .id)"
curl --fail -H "$auth" "$base/$id"; echo
touched="$(curl -fsS -X POST -H "$auth" "$base/$id/touch")"
printf '%s\n' "$touched" | jq .
version="$(printf %s "$touched" | jq -er .lock_version)"
change="$(jq -nc --argjson v "$version" '{title:"release plan v2", lock_version:$v}')"
curl --fail -X PUT -H "$auth" -H "$json" -d "$change" "$base/$id"; echo
curl -s -o /dev/null -w '%{http_code}\n' -X PUT -H "$auth" -H "$json" -d "$change" "$base/$id"
curl --fail -H "$auth" -H "$json" -d '{"titles":["agenda","minutes"]}' "$base/import"; echo
curl -i -H "$auth" -H "$json" -d '{"titles":["draft","  "]}' "$base/import"
for i in 1 2 3; do
  curl -s -o /dev/null -w '%{http_code}\n' -X POST -H "$auth" "$base/export"
done
```

- 创建时 `lock_version` 为 0。后台任务沿用提交者身份，`created_by_id` 和 `updated_by_id` 都是 1001。`touch` 应改变更新时间，保留创建时间。
- 首次修改返回新标题，重复提交旧版本返回 409 `database_version_conflict`。先读取最新版本，在确认变更后重新提交。
- 导入一次接受 1 到 100 个标题，每条非空白且不超过 200 字节。第一批返回两条笔记，含空白标题的第二批应返回 400，整批回滚。
- 导出接口只演示按账号限流。配额上限 2 次，每分钟补 1 次。配额充足时三次请求应依次返回 202、202、429。查看 `Retry-After` 后再试。

最后把服务的数据库地址传给命令行。`notes touch` 只提交任务，需保持服务运行以执行任务。用返回的任务 ID 核对状态，再次读取笔记确认版本变化。并发迁移依赖 [PostgreSQL 容器](../../CONTRIBUTING.md#本地测试服务)。

```bash
KXED__DATABASE__URL="sqlite://$demo_dir/notes.sqlite?mode=rwc" \
  cargo run --locked -p kxed-example-plugin-stack -- notes touch "$id"
curl --fail -H "$auth" "$base/$id"; echo
cargo test --locked -p kxed-example-plugin-stack
cargo xtask services rounds --sql pg --only plugin-stack
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动和配置 | [lib.rs](src/lib.rs) · [main.rs](src/main.rs) · [settings.rs](src/settings.rs) |
| 请求与缓存 | [handlers.rs](src/handlers.rs) · [cache_usage.rs](src/cache_usage.rs) |
| 笔记读写 | [notes/mod.rs](src/notes/mod.rs) · [notes/edit.rs](src/notes/edit.rs) · [notes/export.rs](src/notes/export.rs) · [notes/touch.rs](src/notes/touch.rs) |
| 集成测试 | [tests/integration/](tests/integration) |
