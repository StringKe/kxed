# 给笔记服务接入数据库与审计

用 Cookie 和 JWT 访问笔记服务，验证乐观锁、批量导入和导出限流。默认使用本机存储。

## 启动

在仓库根目录启动 `local` 环境，监听 `127.0.0.1:18080`。

```bash
cargo run --locked -p kxed-example-plugin-stack
```

切到 `KXED_ENV=external` 对接外部 PostgreSQL（含 `reporting` 只读连接）与 Redis 时，显式注入连接串与密钥。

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

## 验证

使用本机配置，另开终端准备 jq。连续访问两次会话接口，再签发 JWT 验证管理员权限。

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

继续使用同一个终端。创建笔记，提交后台更新，再取任务返回的新版本号修改标题。

```bash
base=http://127.0.0.1:18080/private/notes
auth="authorization: Bearer $TOKEN"
json='content-type: application/json'
id="$(curl -fsS -H "$auth" -H "$json" -d '{"title":"release plan"}' "$base" | jq -er .id)"
curl --fail -H "$auth" "$base/$id"; echo
version="$(curl -fsS -X POST -H "$auth" "$base/$id/touch" | jq -er .lock_version)"
change="$(jq -nc --argjson v "$version" '{title:"release plan v2", lock_version:$v}')"
curl --fail -X PUT -H "$auth" -H "$json" -d "$change" "$base/$id"; echo
curl -s -o /dev/null -w '%{http_code}\n' -X PUT -H "$auth" -H "$json" -d "$change" "$base/$id"
curl --fail -H "$auth" -H "$json" -d '{"titles":["agenda","minutes"]}' "$base/import"; echo
for i in 1 2 3; do
  curl -s -o /dev/null -w '%{http_code}\n' -X POST -H "$auth" "$base/export"
done
```

- 首次修改应返回新标题，再用旧版本提交应返回 409。
- 批量导入应返回两条笔记。任一条非法时，整批回滚。
- 账号配额充足时，连续三次导出应依次返回 202、202、429。受限后按 `Retry-After` 等待。

运行自定义命令与测试。并发迁移依赖 [PostgreSQL 容器](../../CONTRIBUTING.md#本地测试服务)。

```bash
cargo run --locked -p kxed-example-plugin-stack -- notes touch "$id"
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
