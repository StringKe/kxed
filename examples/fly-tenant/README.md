# 在 Fly 后台验证租户隔离

分别用运维和业务账号登录，再通过 API 邀请成员。准备 OpenSSL 和 jq，首次运行使用空的本地数据库。

## 启动

在仓库根目录初始化数据库并启动服务。以下命令只适用于本机演示。

```bash
umask 077
test -f /tmp/kxed-fly-tenant.app-key || openssl rand 64 | base64 | tr -d '\n' > /tmp/kxed-fly-tenant.app-key
export SEED_PASSWORD="$(openssl rand -hex 16)"
cargo build --locked -p kxed-example-fly-tenant
export KXED__DATABASE__URL='sqlite:///tmp/kxed-fly-tenant.sqlite?mode=rwc'
export KXED__APP__KEY="$(cat /tmp/kxed-fly-tenant.app-key)"
target/debug/kxed-example-fly-tenant migrate up
KXED__FLY_TENANT__SEED_PASSWORD="$SEED_PASSWORD" target/debug/kxed-example-fly-tenant db seed --force
target/debug/kxed-example-fly-tenant &
server_pid=$!
```

演示账号共用 `$SEED_PASSWORD`。

| 账号 | 租户 | 角色 | 权限与两步验证说明 |
| --- | --- | --- | --- |
| `alice` | `acme` | `admin` | 无 TOTP。管理 `acme` 全量订单、成员邀请与订单发货 |
| `bob` | `acme` | `member` | 无 TOTP。可创建订单，仅能编辑、删除与恢复本人创建的订单 |
| `dave` | `acme` | `member` | 已绑定固定演示 TOTP 种子（Base32：`NN4GKZBNMZWHSLLUMVXGC3TUFVSGC5TF`） |
| `carol` | `globex` | `admin` | 无 TOTP。仅可见并管理 `globex` 租户数据，与 `acme` 完全隔离 |
| `olivia` | `ops` | `operator` | 无业务租户订单权限。拥有 `/` 运维总台与全局用户管理权限 |

多实例需共享数据库和 `app.key`。反向代理部署见 [Fly 配置](../../crates/livecell/docs/FLY-GUIDE.md#部署到反向代理之后)。

## 验证

打开[登录页](http://127.0.0.1:8080/account/login)，分别登录验证权限。

- `olivia` 默认进入 `/t/ops/users`，访问 `/t/ops/orders` 应返回 403。

- `alice` 默认进入 `/t/acme/orders`，可为业务租户添加 `admin` 和 `member`，不能通过邀请接口向 `ops` 添加成员。

在启动服务的终端执行，验证开户、邀请和通知。

```bash
target/debug/kxed-example-fly-tenant fly tenant create initech "Initech"
target/debug/kxed-example-fly-tenant fly user list

curl --silent --write-out ' %{http_code}\n' -H 'Content-Type: application/json' \
  --data '{"username": "erin", "password": "erin-signup-password"}' http://127.0.0.1:8080/api/signup
TOKEN=$(curl --silent -H 'Content-Type: application/json' \
  --data "{\"username\": \"alice\", \"password\": \"$SEED_PASSWORD\", \"tenant\": \"acme\"}" \
  http://127.0.0.1:8080/api/login | jq -r .token)
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  --data '{"username": "erin", "role": "member"}' http://127.0.0.1:8080/api/t/acme/invite
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  --data '{"message": "Export ready"}' http://127.0.0.1:8080/api/notice
```

首次运行应依次得到 201、204 和 204。完成后用 `kill "$server_pid"` 停止示例。以下测试分别检查单机、集群和浏览器行为。

```bash
cargo test --locked -p kxed-example-fly-tenant
cargo xtask fly-cluster
cargo xtask gate --only browser-regression
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与示例数据 | [main.rs](src/main.rs) · [seed.rs](src/seed.rs) |
| 账号与邀请 | [invite.rs](src/invite.rs) · [login.rs](src/login.rs) · [signup.rs](src/signup.rs) |
| 租户和权限 | [tenants.rs](src/tenants.rs) · [roles.rs](src/roles.rs) · [impersonation.rs](src/impersonation.rs) |
| 订单和通知 | [orders/](src/orders) · [notice.rs](src/notice.rs) |
| 后台页面 | [ops.rs](src/ops.rs) · [settings.rs](src/settings.rs) · [i18n/](src/i18n) · [home.rs](src/home.rs) |
