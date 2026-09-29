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

dave 的 TOTP 种子写在 `src/seed.rs` 中，只用于演示和门禁。其他账户在账户页启用 TOTP 时由 `begin_totp` 随机生成密钥与 8 个恢复码。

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
- 登录与二次验证各自有失败计数，5 分钟内最多失败 5 次。每次校验前先用一条条件 UPDATE 占用一次额度，占不到就返回限流，多个进程并发猜同一账户也不会越过上限。
- TOTP 码只接受晚于上次成功的 step，同一个码只能用一次。恢复码按摘要删除，只能用一次。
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
KXED__TASKS__STORAGE__URL='sqlite::memory:' \
  target/debug/kxed-fly-tenant
```

浏览器打开 `http://127.0.0.1:8080/account/login` 登录，选择租户后进入 `/t/<tenant>/orders`。

多进程运行时，每个进程的 `SERVER` 与 `FABRIC` 绑定、`KXED__FABRIC__SEEDS` 与 `KXED__FABRIC__PLACEMENT__QUORUM` 的写法与 [`examples/livecell-cluster`](../livecell-cluster/README.md) 相同，`FLY_TENANT_DATABASE_URL` 指向同一个文件。

两个变量都没有默认值，缺失时进程直接退出：

- 如果各进程各开一个默认文件，登录态、限流计数和订单会按进程分裂，而且不会报错。
- 如果给种子密码设默认值，就等于在源码里写了真实凭据。

SQLite 只适合同一台机器上的多个进程。跨机器部署要把 `src/db.rs`、`src/sessions.rs` 与 `SqlAuthStore` 换成 PostgreSQL 或 MySQL。

## 关键代码

- `src/main.rs`：配置、种子写入、`SqlAuthStore::migrate`、Panel 注册与插件组装。
- `src/accounts/`：`AccountService` 的 SQLite 实现。
  - `login.rs`：登录、二次验证、失败计数与一次性码的消费。
  - `profile.rs`：session 校验、Panel 准入、资料、改密码与租户切换。
  - `enroll.rs`：TOTP 的启用与停用。
- `src/orders/`：订单 `ResourceContract`。
  - `store.rs`：全部带租户与行级条件的 SQL。
  - `form.rs`：表单字段与服务端二次校验。
- `src/sessions.rs`：共享 SQLite 上的 `SessionBackend`。
- `src/totp.rs`：RFC 6238 与恢复码摘要。

## 验证

```bash
cargo test --locked -p kxed-example-fly-tenant
cargo clippy --locked -p kxed-example-fly-tenant --all-targets -- -D warnings
cargo xtask code-shape
cargo xtask fly-cluster
```
