# Fly tenant

Fly 多租户后台的完整接线，是 `cargo xtask fly-cluster` 的被测应用。

这个 example 用一个真实 `kxed::App` 组装以下插件：

- `SessionPlugin`
- `AuthPlugin`
- `FlyAccountPlugin`
- `LivecellPlugin`

`N=1` 与 `N>1` 使用同一份代码，只有配置不同。

账户、登录限流计数、TOTP 与恢复码、cookie session、认证记录和订单都存放在一个 SQLite 文件中。所有进程打开同一个文件，登录态和数据就在全部进程之间共享。

## 种子数据

| 账户 | 租户 | 角色 | 第二因素 |
| --- | --- | --- | --- |
| `alice` | acme | admin | 无 |
| `bob` | acme | member | 无 |
| `carol` | globex | admin | 无 |
| `dave` | acme | member | TOTP，固定种子 `DAVE_TOTP_SECRET` |

四个账户的密码都来自 `FLY_TENANT_SEED_PASSWORD`，长度至少 12 个字符。源码里没有密码，门禁每轮随机生成一个。

dave 的 TOTP 种子写在 `src/seed.rs` 中，只用于演示和门禁。其他账户在账户页启用 TOTP 时由 `begin_totp` 随机生成密钥与 8 个恢复码，恢复码格式为 `xxxxx-xxxxx-xxxxx-xxxxx`。

种子写入可以重复执行。已存在的账户不会被重新哈希，运行期改过的安全戳与 TOTP 状态也不会被覆盖。

## 规则

租户只取自认证 session 里的 `Viewer::tenant()`。URL 和表单字段都不参与租户判定。每次查询、计数与写入都会重新读取成员表，因此撤销成员关系后立即生效。

- 成员可以新建订单，只能改删自己创建的订单。
- admin 可以改删本租户的全部订单。
- 任何人都看不到别的租户的行。按 id 访问别的租户的订单时返回 `Record not found`，与订单不存在的结果相同。

改与删的 SQL 本身带有「创建者本人或本租户 admin」条件。先查权限再写的中间窗口里即使成员关系被撤销，写入也不会越权落地。

`reference` 是业务幂等键。同一个人用同样内容重提一次，会拿回原来的 id，不会写第二行。用不同内容占用同一个 reference 返回冲突。换进程重挂后的重放、超时重试与 SIGSTOP 期间的重提都依赖这条规则。

账户 service 使用下列机制：

- 密码用 argon2 哈希，最多 4 个并发，在阻塞线程里执行。
- 用户名不存在时也校验一次占位哈希，响应时间不会泄露账户是否存在。
- 登录失败按三个维度计数，窗口都是 5 分钟：同一来源对同一账户最多 5 次，同一来源对全部账户最多 20 次，全部来源对同一账户最多 50 次。来源由 host 从连接对端解析，见 `fly.accounts.trusted_proxy`。单按账户计数时任何人连错几次就能锁住已知用户名；按来源分开之后，一个来源猜错只挡住它自己。
- 每次校验前先用一条 upsert 占用一次额度，占不到就返回限流，多个进程并发猜同一账户也不会越过上限。登录成功清掉该账户的计数，同一来源只退回这一次，攻击者用自己的账户登录成功抹不掉之前的失败。
- 二次验证与启用 TOTP 时的确认码共用每账户的失败计数，5 分钟内最多失败 5 次。改密码与启停 TOTP 时重新输入密码另有一个桶，同时计入账户总数。
- TOTP 密钥用 AES-256-GCM 加密后落库，密钥来自 `FLY_TENANT_TOTP_KEY`，附加数据绑定用户 id。数据库文件泄露时第二因素不随之泄露。
- 待启用的 TOTP 密钥 10 分钟内有效，过期后确认会被拒绝，待启用的密钥与恢复码一起清掉，需要重新开始启用。
- TOTP 码只接受晚于上次成功的 step，同一个码只能用一次。恢复码 80 bit，每条用自己的随机盐做 HMAC-SHA256 摘要后保存，使用时按行删除，只能用一次。
- 改密码、启用 TOTP 与停用 TOTP 都会更换安全戳，所有进程上的旧 session 在下一次校验时失效。

## 门禁

```bash
cargo xtask fly-cluster
```

门禁自己构建二进制，并先后以 N=1 与 N=3 拉起真实进程，逐行输出 `C3 N=1 ...` 与 `C3 N=3 ...`，全部通过后输出 `PASS: fly-cluster`。判据见 [`docs/BENCH.md`](../../docs/BENCH.md) 第 3.5 节 C3。门禁只在 POSIX 上运行。

## 手动运行

```bash
cargo build --locked -p kxed-example-fly-tenant
FLY_TENANT_DATABASE_URL='sqlite:///tmp/kxed-fly-tenant.sqlite?mode=rwc' \
FLY_TENANT_SEED_PASSWORD='<至少 12 个字符的本地密码>' \
FLY_TENANT_TOTP_KEY="$(openssl rand -hex 32)" \
  target/debug/kxed-fly-tenant
```

`FLY_TENANT_TOTP_KEY` 是 64 个十六进制字符。同一个数据库文件要一直用同一个值，否则已保存的 TOTP 密钥解不开，相关账户的二次验证返回服务不可用。

浏览器打开 `http://127.0.0.1:8080/account/login` 登录，选择租户后进入 `/t/<tenant>/orders`。

多进程运行时，每个进程的 `SERVER` 与 `FABRIC` 绑定、`KXED__FABRIC__SEEDS` 与 `KXED__FABRIC__PLACEMENT__QUORUM` 的写法与 [`examples/livecell-cluster`](../livecell-cluster/README.md) 相同，`FLY_TENANT_DATABASE_URL` 指向同一个文件，`FLY_TENANT_TOTP_KEY` 取同一个值。

三个变量都没有默认值，缺失或格式不对时进程直接退出：

- 如果各进程各开一个默认文件，登录态、限流计数和订单会按进程分裂，而且不会报错。
- 如果给种子密码设默认值，就等于在源码里写了真实凭据。
- 如果各进程的 TOTP 密钥不同，一个进程写入的密钥另一个进程解不开；写进源码的默认密钥又等于没有加密。

SQLite 只适合同一台机器上的多个进程。跨机器部署要把 `src/db.rs`、`src/sessions.rs` 与 `SqlAuthStore` 换成 PostgreSQL 或 MySQL。

## 关键代码

- `config/auth.toml`：`auth.default_policy` 默认要求登录，只把 `/account` 列为匿名路径，Panel 与新增路由都要求登录。
- `src/main.rs`：配置、种子写入、`SqlAuthStore::migrate`、Panel 注册与插件组装。
- `src/accounts/`：`AccountService` 的 SQLite 实现。
  - `login.rs`：登录、二次验证与一次性码的消费。
  - `limits.rs`：按（账户, 来源）、来源与账户分桶的登录失败计数。
  - `profile.rs`：session 校验、Panel 准入、资料、改密码与租户切换。
  - `enroll.rs`：TOTP 的启用与停用，待启用密钥的期限。
- `src/orders/`：订单 `ResourceContract`，校验与提交面由 `form()` 派生。
  - `store.rs`：全部带租户与行级条件的 SQL。
  - `form.rs`：表单字段与服务端二次校验，不合格的字段以 `ResourceError::invalid(..).on_field(..)` 退回表单。
- `src/secrets.rs`：TOTP 密钥的 AES-256-GCM 加密。
- `src/sessions.rs`：共享 SQLite 上的 `SessionBackend`。
- `src/totp.rs`：RFC 6238 与加盐的恢复码摘要。

## 验证

```bash
cargo test --locked -p kxed-example-fly-tenant
cargo clippy --locked -p kxed-example-fly-tenant --all-targets -- -D warnings
cargo xtask code-shape
cargo xtask fly-cluster
```
