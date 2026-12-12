# fly-tenant

演示面向 SaaS 场景的多租户订单履约与平台运维后台：一套代码覆盖密码加 TOTP 两步登录、租户与创建人行级数据隔离、主从表 CRUD、实时发货看板、运行期乐观锁设置页以及内建 `fly` 账户运维 CLI。

## 核心看点

- **开箱即用的账户与会话安全**：`FlyAccountPlugin::seaorm` 内置账户表、Cookie 会话、TOTP 两步验证与 `fly` 运维命令，见 [Fly 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) 与 [账户运维命令](../../crates/livecell/docs/FLY.md#账户运维命令)。
- **租户与行级双重隔离**：租户身份只取自受验证会话的 `Viewer::tenant()`，订单列表、详情、回收站及条件写全程受 `DataScope` 与 `OrderPolicy` 约束，见 [租户权限与数据条件](../../crates/livecell/docs/FLY.md#租户权限与数据条件)。
- **主从关联与实时看板**：订单 CRUD 直接绑定 `orders.*` 六个 procedure，明细子表经 `Panel::relation::<Orders>` 挂载（见 [关联 CRUD 页面](../../crates/livecell/docs/FLY.md#关联-crud-页面)），`/t/{tenant}/board` 发货台订阅 `orders.feed` 实时刷新。
- **独立运维面板与多语言**：运维租户 `ops` 在根路径 `/` 管理租户目录、任务队列、死信、请求记录与 `OrderSettings` 动态配置页（见 [Fly 设置页](../../crates/plugins/docs/SETTINGS.md#fly-设置页)），支持中英切换、顶栏全局搜索与模拟登录。

```mermaid
flowchart LR
    auth["FlyAccountPlugin::seaorm<br/>Session + TOTP + fly 命令"] --> tenant["租户 Panel /t/{tenant}<br/>概览 · 订单与明细 · 发货台 · 成员"]
    auth --> ops["运维 Panel /<br/>租户目录 · 队列/死信 · 订单设置 · 全局用户"]
    tenant --> db["共享 SQL 数据库<br/>SeaOrmStore + DataScope + 审计软删除"]
    ops --> db
```

## 本地运行

生成本机应用主密钥 `app.key`，执行数据库迁移与演示种子初始化，再启动服务（默认监听 `127.0.0.1:8080`；切中文默认界面可加 `KXED__I18N__DEFAULT_LOCALE=zh-CN`）：

```bash
test -f /tmp/kxed-fly-tenant.app-key || openssl rand 64 | base64 | tr -d '\n' > /tmp/kxed-fly-tenant.app-key
export SEED_PASSWORD='<至少 12 个字符的本地密码>'
cargo build --locked -p kxed-example-fly-tenant
export KXED__DATABASE__URL='sqlite:///tmp/kxed-fly-tenant.sqlite?mode=rwc'
export KXED__APP__KEY="$(cat /tmp/kxed-fly-tenant.app-key)"
target/debug/kxed-example-fly-tenant migrate up
KXED__FLY_TENANT__SEED_PASSWORD="$SEED_PASSWORD" target/debug/kxed-example-fly-tenant db seed --force
target/debug/kxed-example-fly-tenant &
```

`db seed` 创建的五个演示账号（密码均为 `$SEED_PASSWORD`）：

| 账号 | 租户 | 角色 | 权限与两步验证说明 |
| --- | --- | --- | --- |
| `alice` | `acme` | `admin` | 无 TOTP；管理 `acme` 全量订单、成员邀请与订单发货 |
| `bob` | `acme` | `member` | 无 TOTP；可创建订单，仅能编辑、删除与恢复本人创建的订单 |
| `dave` | `acme` | `member` | 已绑定固定演示 TOTP 种子（Base32：`NN4GKZBNMZWHSLLUMVXGC3TUFVSGC5TF`） |
| `carol` | `globex` | `admin` | 无 TOTP；仅可见并管理 `globex` 租户数据，与 `acme` 完全隔离 |
| `olivia` | `ops` | `operator` | 无业务租户订单权限；拥有 `/` 运维总台与全局用户管理权限 |

部署在反向代理后方时须注入 `KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`（见 [部署到反向代理之后](../../crates/livecell/docs/FLY-GUIDE.md#部署到反向代理之后)）；多实例运行需共享数据库与 `app.key`，并配置 `security-redis` 限流或显式声明 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=rate_limit`。

## 验证请求

从登录页直接登录时，`olivia` 进入 `/t/ops/users`，`alice` 进入 `/t/acme/orders`。显式指定的站内返回路径优先。运维人员访问 `/t/ops/orders` 仍会收到 403。

在业务租户中，管理员可以添加成员和修改成员角色。两处都只能选择 `admin` 或 `member`。示例通过 `with_role_labels` 为这两个角色和运维角色 `operator` 登记中英文名称。运维人员在 `ops` 租户管理全站用户，从「租户」页开通租户并选择首位成员。示例用 `with_initial_role(roles::ADMIN)` 指定该成员的角色。去掉这项配置后，运维人员只能查看租户。模拟登录时不能选择自己或运维租户中的其他账户。

邀请接口和成员页共用业务租户的管理规则。即便在 `ops` 租户里给某个账户指定了 `admin`，该账户也不能通过业务邀请接口向 `ops` 添加成员。

登录页从 `/_livecell/assets/` 匿名加载样式和主题脚本。此配置只覆盖静态资源目录，Livecell 命令仍要求登录。

浏览器打开 `http://127.0.0.1:8080/account/login` 登录体验各角色视图。在同一终端可验证内建 `fly` 账户运维命令与 JSON API（自助开户、登录取令牌、成员邀请与跨标签页即时通知）：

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

预期 `signup` 返回 `201`，`invite` 与 `notice` 均返回 `204`（结束手工验证后执行 `kill %1` 关闭后台进程）。运行单机测试、多节点故障集群验证（判据见 [RELIABILITY 的 C3](../../docs/RELIABILITY.md#c3-fly-多租户后台)）与 Chrome 浏览器回归：

```bash
cargo test --locked -p kxed-example-fly-tenant
cargo xtask fly-cluster
cargo xtask gate --only browser-regression
```

## 关键源码

| 文件或目录 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 组装 `SecurityPlugin`、`SeaOrmPlugin`、`SettingsPlugin`、`NotifyPlugin`、`FlyAccountPlugin`、`LivecellPlugin` 与 `OpsPanel` |
| [src/orders/](src/orders) | 订单实体、`orders.*` 六个 procedure、行级 `OrderPolicy`、`DataScope`、`lines/` 明细子表与 `board/` 实时发货台 |
| [src/invite.rs](src/invite.rs)、[src/notice.rs](src/notice.rs) | `members.invite` 租户邀请与 `viewer.notice` 跨进程即时通知 mutation |
| [src/login.rs](src/login.rs)、[src/signup.rs](src/signup.rs) | 密码加 TOTP 两步 JSON 登录与匿名自助注册路由 |
| [src/ops.rs](src/ops.rs)、[src/settings.rs](src/settings.rs)、[src/tenants.rs](src/tenants.rs) | 根路径 `/` 运维面板、`OrderSettings` 乐观锁配置组与只读租户目录 |
| [src/roles.rs](src/roles.rs)、[src/impersonation.rs](src/impersonation.rs) | 租户角色枚举，以及仅限 `ops` 管理员触发模拟登录的授权策略 |
| [src/i18n/](src/i18n)、[src/home.rs](src/home.rs)、[src/seed.rs](src/seed.rs) | 双语文案词典、租户概览统计卡与 `DemoSeeder` 演示数据生成器 |
