# Fly tenant

给要做多租户后台的开发者：一个完整的 Fly 后台，密码加可选 TOTP 登录，订单 CRUD 按租户与行级规则授权，开户与改密用 binary 自带的 `fly` 命令。

## 演示的能力

- `FlyAccountPlugin::seaorm` 一个入口接好账户、cookie session 与认证记录，见 [Fly 合同的账户与会话](../../docs/FLY.md#账户与会话)
- 租户只取自认证 session，每条查询、计数与写入带租户与行级条件，见 [租户权限与数据条件](../../docs/FLY.md#租户权限与数据条件)
- `DemoSeeder` 经 `db seed` 写演示账户，`fly` 命令做日常账户运维
- 订单下的订单明细是 `RelationPages` 加 `HasMany` 的一对多关联页，见 [Fly 合同的关联 CRUD 页面](../../docs/FLY.md#关联-crud-页面)
- 内置成员页（租户 admin 管本租户成员）与用户管理页（只给单独的运维租户 ops 里的 operator），见 [Fly 合同的内置成员页与用户管理页](../../docs/FLY.md#内置成员页与用户管理页)
- `en` 与 `zh-CN` 两种界面语言，资源名、列名、字段说明与失败文案都随页面语言切换，见 [Fly 合同的界面语言](../../docs/FLY.md#界面语言)
- 运行期设置：`SettingsPlugin` 存一组订单开票规则，运维在 Fly 设置页 `SettingsPage` 里修改，见 [settings README 的 Fly 设置页](../../plugins/settings/README.md#fly-设置页)
- 同一份代码跑多个进程，登录态与数据经共享库在进程之间共享

一个真实 `kxed::App` 组装以下插件：

- `SecurityPlugin`
- `SeaOrmPlugin::new()`（按 `database.url` 建连接池，`.migrate` 登记迁移，负责 readiness 探测与停机关池）
- `SettingsPlugin`（设置组整组带版本存进业务库的 `kxed_settings`）
- `NotifyPlugin`（顶栏通知中心读的站内信）
- `FlyAccountPlugin::seaorm`（在 `SeaOrmPlugin` 的库上建账户 service，内含 `SessionPlugin` 与带 session 的 `AuthPlugin`，应用不再单独注册这两个）
- `LivecellPlugin`
- 应用自己的 `OpsPanel`（`src/ops.rs`，在账户 plugin 之后注册根路径的运维 Panel）

`N=1` 与 `N>1` 使用同一份代码，只有配置不同。

账户、登录限流计数、TOTP 与恢复码、cookie session、认证记录和订单都存放在一个 SQLite 文件中。账户部分由框架的 `SeaOrmAccountService` 实现，session 由框架的 `SqlSessionStore` 存储，示例代码只有订单与种子数据。所有进程打开同一个文件，登录态和数据就在全部进程之间共享。

## 种子数据

演示数据由 `src/seed.rs` 的 `DemoSeeder` 写入。它用 `SeaOrmPlugin::seed::<DemoSeeder>()` 登记，由 `db seed` 命令执行，经账户管理面建两个业务租户、一个运维租户 `ops` 与五个账户：

| 账户 | 租户 | 角色 | 两步验证 |
| --- | --- | --- | --- |
| `alice` | acme | admin | 无 |
| `bob` | acme | member | 无 |
| `carol` | globex | admin | 无 |
| `dave` | acme | member | TOTP，固定种子 `DAVE_TOTP_SECRET` |
| `olivia` | ops | operator | 无 |

五个账户的密码都来自 `fly_tenant.seed_password`（环境变量 `KXED__FLY_TENANT__SEED_PASSWORD`），长度至少 12 个字符。这个键只有 `db seed` 读：只在运行 `db seed` 的那一次设它，服务进程与其余命令不需要，没设时 `db seed` 以 64 退出。源码里没有密码，门禁每轮随机生成一个。

dave 的 TOTP 种子写在 `src/seed.rs` 中，只用于演示和门禁。其他账户在账户页启用 TOTP 时由 `begin_totp` 随机生成密钥与 8 个恢复码，恢复码格式为 `xxxxx-xxxxx-xxxxx-xxxxx`。

`db seed` 是破坏性命令，终端上要确认，脚本里带 `--force`。它不迁移，新库上先运行 `migrate up`。它可以重复执行：已存在的账户不会被重新哈希，运行期改过的安全戳与 TOTP 状态也不会被覆盖。服务进程启动时只迁移、不写数据，没有运行过 `db seed` 的库里没有任何账户。命令的规则见 [SeaORM plugin 的 Seeder](../../plugins/seaorm/README.md#seeder)。

## 手动运行

`app.key` 只在第一次运行前生成一次，写进文件，之后每次启动都读同一个文件：

```bash
test -f /tmp/kxed-fly-tenant.app-key || openssl rand 64 | base64 | tr -d '\n' > /tmp/kxed-fly-tenant.app-key
```

本机用明文 HTTP 访问，`config/environments/local/session.toml` 因此关掉 session cookie 的 `Secure` 标记。部署时设 `KXED_ENV`（例如 `production`），进程就不读 local 目录，保持默认值 `true`；没设 `KXED_ENV` 时缺省环境就是 `local`，读到这个目录的进程绑在回环之外时拒绝启动：

```bash
export SEED_PASSWORD='<至少 12 个字符的本地密码>'
cargo build --locked -p kxed-example-fly-tenant
export KXED__DATABASE__URL='sqlite:///tmp/kxed-fly-tenant.sqlite?mode=rwc'
export KXED__APP__KEY="$(cat /tmp/kxed-fly-tenant.app-key)"
target/debug/kxed-example-fly-tenant migrate up
: "${SEED_PASSWORD:?先 export SEED_PASSWORD=<至少 12 个字符的本地密码>}"
KXED__FLY_TENANT__SEED_PASSWORD="$SEED_PASSWORD" target/debug/kxed-example-fly-tenant db seed
target/debug/kxed-example-fly-tenant &
```

密码只在第一行输入一次，存进本终端的 `SEED_PASSWORD`；漏了第一行时 `db seed` 前的那一行报错提示，这时不要继续往下贴。`migrate up` 建表，`db seed` 确认后写入种子账户，两条只在新库上需要运行一次，种子密码只经 `KXED__FLY_TENANT__SEED_PASSWORD` 交给 `db seed`；最后一条在后台启动服务，下文的 curl 在同一个终端继续用 `SEED_PASSWORD` 登录，用完 `kill %1` 停止服务。配置的来源与多进程写法见下文 [配置](#配置)。

## 运维命令

注册了 `FlyAccountPlugin`，binary 就带 `fly` 命令，真实后台用它们开户，不需要自己写 seeder。下面的命令在上一节的终端运行，它已经 `export` 了 `KXED__DATABASE__URL` 与 `KXED__APP__KEY`；换一个终端时先 `export` 同样的这两个变量。`fly tenant create` 遇到已存在且名字相同的租户时输出 `created: false`；名字不同以 1 退出，不改名：

```bash
target/debug/kxed-example-fly-tenant fly tenant create initech "Initech"
target/debug/kxed-example-fly-tenant fly user create erin
target/debug/kxed-example-fly-tenant fly member add initech erin --role admin
target/debug/kxed-example-fly-tenant fly member update initech erin --role member --allow-no-manager
target/debug/kxed-example-fly-tenant fly user list
target/debug/kxed-example-fly-tenant fly user password erin
target/debug/kxed-example-fly-tenant fly totp reset dave
target/debug/kxed-example-fly-tenant fly user disable bob
```

`src/main.rs` 在 plugin 上写了 `with_roles::<Roles>()`，`fly member update` 与 `fly member remove` 据此知道 `admin` 是管理员角色，改动会让租户里不再有 admin 时什么都不改、以 1 退出；上面 erin 是 initech 唯一的 admin，降成 member 是有意为之，所以写 `--allow-no-manager`。`fly member add` 与 `update` 的 `--role` 只收 `admin` 与 `member`（运维租户 ops 另收 `operator`），写成 `Admin` 时以 64 退出并列出可选值。开户、建租户、加入成员与其余授予或改变访问的写入都在日志里留一条 target 为 `kxed::livecell::admin` 的记录，动作与字段见 [SECURITY.md 的 Fly 账户](../../SECURITY.md#fly-账户)。密码与 TOTP 密钥在终端上不回显地提示输入；脚本里从 stdin 传入（`fly user create erin < password.txt`），破坏性命令另带 `--force`。`fly user list` 的结果带 `next` 时把它传给 `--after` 取下一页。全部命令、输入约定与报错见 [Fly 合同的账户运维命令](../../docs/FLY.md#账户运维命令)。`migrate status`、`migrate up` 与 `migrate down` 管迁移，命令进程不自动迁移，规则见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。这些命令与服务进程读同一组 `KXED__` 变量。`tests/commands/` 用真实进程覆盖它们。

## 规则

租户只取自认证 session 里的 `Viewer::tenant()`。URL 和表单字段都不参与租户判定。每次查询、计数与写入都会重新读取成员表，因此撤销成员关系后立即生效。

- 成员可以新建订单，只能改删自己创建的订单。
- admin 可以改删本租户的全部订单。
- 任何人都看不到别的租户的行。按 id 访问别的租户的订单时返回 `Record not found`，与订单不存在的结果相同。
- 订单 ID 由自增主键从 1 起分配。`/t/acme/orders/0` 这类 ID 为 0 或负数的地址不指向任何订单，详情与编辑页出「请求无效」结果页（en `Invalid request`），说明是「链接里的订单 ID 从 1 开始，请检查链接或回到列表」，出口回到订单列表。

侧栏另有「成员」与「用户」两项。业务租户的角色写在 `src/roles.rs`：`admin` 管成员，`member` 不管，页面上按语言显示 `src/i18n` 目录里的「管理员」「成员」（英文 Administrator、Member）。alice 与 carol 是各自租户的 admin，在「成员」里列出本租户成员、按用户名加入已有账户、从这两个角色里选角色、改角色与移出，租户里最后一个 admin 不会被降级或移出；bob 与 dave 是 member，导航里看不到这一项，直接打开 `/t/acme/members` 得到无权页。「用户」（`/t/ops/users`）只给运维租户 ops 的 operator，也就是 olivia（她只属于 ops，登录后直接进入这个租户）：开户、开通租户并指定它的第一个 admin、按用户名开头搜索、停用与启用、重置密码、重置两步验证与删除，这些操作对账户的全部租户生效，所以 acme 与 globex 的 admin 都看不到它；停用、重置与删除要在弹窗里输入 olivia 自己的密码。`operator` 不在 `src/roles.rs` 的角色里，业务租户的 admin 在成员页授予不了它；写进去或同名时 `config check` 与启动都报错。运维租户不承载业务数据：订单只对 `src/roles.rs` 里的 `admin` 与 `member` 开放，olivia 登录后落在 `/t/ops/orders` 得到无权页，从侧栏进「用户」。谁都不能在这两页停用、重置、移出或降级自己。

根路径 `/` 是另一个 Panel「运维」（`src/ops.rs`），只给当前租户是 ops 的 operator，有下面几项：

- 「租户」（`src/tenants.rs`）：全部租户的 ID 与名称，只读。olivia 打开 `/` 看到 acme、globex 与 ops 三行；业务租户的账户打开 `/` 得到 403 无权页，这张列表就在根路径，没有「返回上一级」，结果页的出口是「返回账户页」（en `Return to your account`），整页跳到 `/account/profile`。
- 「队列」（`/queues`）、「死信」（`/dead-letters`）与「请求记录」（`/requests`）：Fly 内置的 Task 与请求运维页，olivia 登录后从 `/` 的侧栏进入，判定与设置页同一套运维范围，其他人在导航里看不到，直接打开得到 403。请求记录来自 `InspectPlugin`，debug 构建缺省记录，release 构建写 `inspect.enabled = true` 才有这一项。页面合同见 [Fly 的队列页与死信页](../../docs/FLY.md#队列页与死信页) 与 [请求记录页](../../docs/FLY.md#请求记录页)。
- 「Order settings」（`/settings/orders`）：`src/settings.rs` 的 `OrderSettings` 是一组 `#[derive(SettingsGroup)]` 声明的开票规则，发票号前缀与付款期限天数是必填的文本框与整数框，逾期费率是可以留空的数字框，金额是否含税是开关。付款期限限 0 到 365 天、逾期费率限 0 到 100，范围写在字段的 `#[serde(deserialize_with = ..)]` 里，设置页保存前按同一份反序列化检查，超出时整组不保存并提示逐项检查；没有保存过时显示 `Default` 的值（`INV`、30 天、不收逾期费、含税）。示例自身不开票，开票等业务代码用 `ctx.settings::<OrderSettings>()` 读取这组值。页面是 `SettingsPage<OrderSettings>`，每次打开读取当前值与版本，保存以这个版本为条件：别人在此期间保存过时，提交区上方提示冲突并给出「Reload」，重新加载后在对方的值上修改。权限按 `with_operators` 登记的运维范围判定，保存前重读角色；页面经 `Panel::authorized_page` 注册，导航条目只对运维显示，业务租户的账户看不到这一项，直接打开地址得到 403 无权页。标题、字段名与说明用 derive 上的 `label_key`、`help_key` 指向 `src/i18n` 目录里的文案，侧栏条目用 `Label::new` 取同一条标题，随页面语言切换（中文是「订单设置」）。

`SettingsPage` 构造时要应用的 `AppCtx`，账户 plugin 的 `with_panels` 回调拿不到 AppState，所以运维 Panel 不写在回调里，由 `OpsPanel` 在 start 时从 AppState 取账户句柄、连接池与 `LivecellRuntime` 注册；它声明依赖 `FlyDatabaseAccountPlugin` 与 `SettingsPlugin`，启动排在两者之后。

页面之外另有一个 JSON 接口 `POST /api/t/{tenant}/invite`（`src/invite.rs`），请求体 `{"username": "carol", "role": "member"}`：handler 用参数 `RequestViewer` 取登录者，经 `admin_of`（`actor_of` 取调用者再交给 `admin_for`）按成员页同一组上限加入成员。未登录 401；别的用户体系、不是这个租户的 admin，或凭据是 abilities 不含 `*` 的 token 时是 403 `fly_account_denied`；成功 204。

`POST /api/notice`（`src/notice.rs`）演示页面之外按收件人弹即时通知，请求体 `{"message": "Export ready"}`：handler 写 `ctx.livecell()?.notify(identity.uid(), ..)`，提示出现在登录者已打开的全部后台页面，N>1 时由持有这些页面的进程推出；不落库。未登录 401，成功 204。组件事件里的 `ctx.notify` 只显示在发起它的 page，跨标签页的提示用这个写法。

自助注册有两个入口，都只开户、不加入任何租户：把匿名访客加进 acme 这类承载业务数据的租户，等于把这个租户的订单开放给所有人。新账户登录后没有租户，落在账户页，打不开任何后台页，由租户管理员经上面的 invite 接口加入。

- 页面：`src/main.rs` 在账户 plugin 上写了 `.with_registration()`，登录页下方的「Create an account」链到 `/account/register`，填用户名、密码与确认密码后直接登录。
- JSON 接口 `POST /api/signup`（`src/signup.rs`），请求体 `{"username": "erin", "password": "..."}`，与下面的 JSON 登录一起写在 `config/auth.toml` 的 `anonymous_paths`。handler 调与页面同一个入口 `FlyAccounts::register`，成功 201 返回账户 id，这个 session 随即已登录。

两个入口与登录页、JSON 登录共用账户库里同一份按来源的额度：同一来源 300 秒内的注册与失败登录合计 20 次，用户名被占用与密码太短也计数，满额后注册与登录都是 429 并带 `Retry-After`；额度存在账户库里，多进程共享。用户名被占用 409 `username_taken`，密码太短 422 `password_too_short`。注册只有开户一步写入，失败时不会留下半截的成员关系。

给 SPA 与移动端的 JSON 登录是 `POST /api/login` 与 `POST /api/login/two-factor`（`src/login.rs`），用 `ctx.fly_two_factor()?` 的 `login` 与 `verify` 完成密码一步与 TOTP 一步，验过签发 bearer token，写法见 [Fly 合同的账户与会话](../../docs/FLY.md#账户与会话)。密码一步的请求体是 `{"username": "alice", "password": "...", "tenant": "acme"}`：没启用 TOTP 的 alice 直接得到 `{"token": ".."}`，启用了 TOTP 的 dave 得到 `{"two_factor": "<challenge>"}`，再把 `{"challenge": "..", "code": ".."}` 交给第二步换 token。凭据不符 401 `invalid_credentials`，码不符 401 `invalid_two_factor`；第二步的失败与登录页的两步验证共用账户库里的同一份计数。

照上文 [手动运行](#手动运行) 在后台启动服务后，在同一个终端调用这些接口。signup 与 JSON 登录匿名调用；invite 先按登录页的表单登录、把 session cookie 存进 `cookies.txt`，带 cookie 的写请求要带同源 `Origin`，否则 SecurityPlugin 的同源检查以 403 拒绝（规则见 [Security 的 CSRF](../../plugins/security/README.md)）：

```bash
curl --silent --write-out ' %{http_code}\n' -H 'Content-Type: application/json' --data '{"username": "erin", "password": "erin-signup-password"}' http://127.0.0.1:8080/api/signup
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | sed -n 's/.*name="csrf" type="hidden" value="\([^"]*\)".*/\1/p')
curl --silent --output /dev/null --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode "password=$SEED_PASSWORD" http://127.0.0.1:8080/account/login
curl --silent --output /dev/null --write-out '%{http_code}\n' --cookie cookies.txt -H 'Origin: http://127.0.0.1:8080' -H 'Content-Type: application/json' --data '{"username": "erin", "role": "member"}' http://127.0.0.1:8080/api/t/acme/invite
curl --silent -H 'Content-Type: application/json' --data "{\"username\": \"alice\", \"password\": \"$SEED_PASSWORD\", \"tenant\": \"acme\"}" http://127.0.0.1:8080/api/login
CHALLENGE=$(curl --silent -H 'Content-Type: application/json' --data "{\"username\": \"dave\", \"password\": \"$SEED_PASSWORD\", \"tenant\": \"acme\"}" http://127.0.0.1:8080/api/login | sed -n 's/.*"two_factor":"\([^"]*\)".*/\1/p')
curl --silent -H 'Content-Type: application/json' --data "{\"challenge\": \"$CHALLENGE\", \"code\": \"$(oathtool --totp -b NN4GKZBNMZWHSLLUMVXGC3TUFVSGC5TF)\"}" http://127.0.0.1:8080/api/login/two-factor
```

alice 与 dave 用手动运行第一行存下的 `SEED_PASSWORD` 登录，不再输入密码；signup 那一行输出账户 id 与 `201`，invite 那一行输出 `204`，alice 的 JSON 登录输出 `{"token":"..."}`，最后一行用 dave 的 TOTP 码换出 token。

`NN4GKZBNMZWHSLLUMVXGC3TUFVSGC5TF` 是 `src/seed.rs` 里 `DAVE_TOTP_SECRET` 的 base32 写法，没有 `oathtool` 时把它加进验证器 App，用 App 显示的 6 位码替换那一段。

`src/tests/mod.rs` 经应用的真实 router、认证中间件与限流器覆盖这些结局：signup 的 201（同一个 session 随即能打开账户页）、409、422 与带 `Retry-After` 的 429，invite 未登录的 401、收窄 token 与别的租户的 403，以及 alice 的 204；JSON 登录的 alice 直接得到 token、dave 先得到 challenge 再换 token、错误凭据 401；`src/orders/tests/signup.rs` 确认新账户在 acme 没有角色、读不到 acme 的订单。`src/tests/browser.rs` 用 `LiveBrowser` 在真实 Chrome 里走一遍：alice 在登录页填用户名与密码，落在 acme 的空订单列表，新建一条订单后在列表里看到它。

订单是 SeaORM 实体 `fly_orders`（`src/orders/entity.rs`）。新建、修改与删除走 `SeaOrmStore`：新建的 `DataScope` 固定租户与创建者，改删的 `DataScope` 在租户条件上再 `restrict`「创建者本人或本租户 admin」，admin 判定是写语句里的 `EXISTS` 子查询。先查权限再写的中间窗口里即使成员关系被撤销，写入也不会越权落地。列表与详情用同一实体按租户过滤，并经 `find_also_related` 带出创建者的显示名。

每张订单下有订单明细（`src/orders/lines/`），地址是 `/t/<tenant>/orders/<id>/lines`，用 `Panel::relation::<Orders>(..)` 挂进后台 Panel，列表、新建、详情与编辑四页都绑定路由里的订单，带侧栏、顶栏与面包屑，面包屑里的「Order details」一段链回所属订单。数据走 `HasMany`：上级订单只取本租户里未删除的行，明细按租户隔离，外键固定为路由里的订单，表单里的同名字段改不了它；增改删明细的 `HasMany` 在上级条件上另带改删订单的同一条「创建者本人或本租户 admin」条件，其余成员只读。新建页打开之后订单被删进回收站时，提交以 Fly 的关联失败文案「上级记录不存在，可能已被删除，请刷新后重试」（en `Parent record not found; it may have been deleted, so reload and try again`）显示在提交区上方，明细不会写进回收站里的订单。

订单实体带 9 个审计列，两个 `SeaOrmStore` 都调用了 `with_audit`，删除因此是软删除：订单进入本租户的回收站（列表页头的「回收站」切换），列表、详情与首页汇总都不再计入它。回收站里成员只看到自己的订单，admin 看到本租户全部；创建者本人与本租户 admin 可以恢复，恢复走改删同一个 `DataScope`。

`reference` 是业务幂等键。同一个人用同样内容重提一次，会拿回原来的 id，不会写第二行。用不同内容占用同一个 reference 返回冲突，回收站里的订单仍占着它的 reference，再用同一个 reference 新建也返回冲突，需要的话恢复那张订单。换进程重挂后的重放、超时重试与 SIGSTOP 期间的重提都依赖这条规则。

账户由 `FlyAccountPlugin::seaorm`（`kxed` 的 `livecell-fly-seaorm` feature）一个入口接好，它在 start 时构造框架的参考实现 `SeaOrmAccountService`。密码哈希、三维登录限流、TOTP 密钥加密与恢复码的规则见 [`docs/FLY.md`](../../docs/FLY.md#参考实现-seaormaccountservice)。示例只做三件事：

- 注册 `SeaOrmPlugin::new().migrate::<Migrator>(lock)`：它按 `database.url` 建连接池，按 `database.health_check_*` 探测，业务池占满时用复查池确认数据库仍能应答，连续失败达到阈值时 `/readyz` 返回 503，停机时按关停预算关池。`src/db/` 的 `Migrator` 先列 `NotifyStore::migrations()` 的站内信表，再列 `SeaOrmAccountService::migrations()` 的账户表与 `SettingsPlugin::migrations()` 的设置表，最后是订单表与订单明细表，服务进程启动时由 `SeaOrmPlugin` 在迁移锁下执行，规则见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。
- `DemoSeeder` 用管理面写入种子租户、账户与成员关系，dave 的 TOTP 种子经 `import_totp` 导入。
- 订单的 `Scope` 每次经 `FlyAccounts::member_role_of` 重新读取成员角色，调用者的账户 id 经 `FlyAccounts::actor_of` 取得，两者都只认账户所属 guard 的 viewer。

认证记录与 cookie session 由 `FlyAccountPlugin::seaorm` 存进同一个数据库，它在 start 时建 `kxed_auth_*` 与 `kxed_session_records` 表，表结构与过期清理见 [Session](../../plugins/session/README.md) 与 [认证合同](../../docs/AUTH.md#存储与生命周期)。

加密 TOTP 密钥用的密钥从应用主密钥 `app.key`（环境变量 `KXED__APP__KEY`）按用途派生，手动运行只设这一个变量；也可以显式写 `fly.accounts.totp_key`（`KXED__FLY__ACCOUNTS__TOTP_KEY`，64 个十六进制字符），`cargo xtask fly-cluster` 等门禁走这条路径；显式写了也仍要 `app.key`，JSON 两步登录用它签 challenge。验证器 App 里显示的服务名由 `config/fly.toml` 的 `totp_issuer` 设为 `kxed-fly-tenant`。

## 镜像

`Dockerfile` 构建以 `KXED_ENV=production` 启动的 image，业务 HTTP 在 8080，`/readyz` 与 `/metrics` 在 9090；`KXED__DATABASE__URL`、`KXED__APP__KEY`（JSON 两步登录要它，TOTP 加密密钥可另设显式的 `KXED__FLY__ACCOUNTS__TOTP_KEY`）与 `KXED__SECURITY__TRUSTED_PROXY__POLICY` 由部署注入，种子密码只在运行 `db seed` 的那次注入。

## 配置

配置全部经 `ConfigLoader` 的 typed section 读取：`database` 是 `kxed-plugin-seaorm` 的 `DatabaseConfig`，`config/database.toml` 写了连接池大小，`sqlite_journal_mode = "wal"` 只接受 `sqlite:` 地址，写在 `config/environments/local/database.toml`；`fly.accounts` 是 Fly 账户入口的配置；`fly_tenant` 是本示例的 `FlyTenantConfig`（`src/config.rs`），只有种子密码；`settings` 是 `SettingsPlugin` 的配置，示例不写，`settings.refresh_interval` 取缺省的 5s。已保存的 TOTP 密钥按当前 key 加密，换 `app.key` 时把旧 key 移进 `app.previous_keys`（显式的 `totp_key` 移进 `fly.accounts.previous_totp_keys`），删旧 key 之前运行一次 `target/debug/kxed-example-fly-tenant fly totp rekey`，步骤见 [Fly 合同的账户运维命令](../../docs/FLY.md#账户运维命令)；直接换掉而不保留旧 key 时，相关账户的两步验证返回服务不可用。

`security` 是 `SecurityPlugin` 的配置，只有 local 环境的 `config/environments/local/security.toml` 把 `trusted_proxy.policy` 设为 `peer`，部署环境由清单按拓扑写这个键；`max_body_bytes` 的默认值与 Livecell 上传上限同为 2 MiB，不用写。登录限流的来源是 Security 按这个策略还原的客户端地址（与 handler 的 `ClientIp` 相同）。`peer` 适合客户端直连本进程。前面放同机 Caddy 或 NGINX 时，所有连接的对端都是代理 IP，任何人连续输错密码都会让全部用户一起被拒绝登录；这时把策略改成 `forwarded_headers`（`KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`），并让代理改写 `X-Forwarded-For`，见 [Fly 教程的部署到反向代理之后](../../docs/FLY-GUIDE.md#部署到反向代理之后)。

后台界面有 `en` 与 `zh-CN` 两种语言。`src/main.rs` 用 `LivecellPlugin::with_messages(&i18n::MESSAGES)` 把 SDUI 与 Fly 内置目录连同订单文案一次交给 runtime；开了 `sdui` 的 `LivecellPlugin` 缺省装 SDUI 的通知渲染器，通知关闭键按 page 语言显示；`config/i18n.toml` 是唯一的语言清单：`supported = ["en", "zh-CN"]`、`default_locale = "en"`。后台页面、登录、账户页与 API handler 的参数 `RequestLanguage` 都按 `kxed_locale` cookie、`Accept-Language` 的顺序在同一份清单里协商；要让中文作默认，设 `KXED__I18N__DEFAULT_LOCALE=zh-CN`。清单里写了目录没有的语言时启动失败。

订单自己的文案在 `src/i18n/en.ftl` 与 `src/i18n/zh-CN.ftl`，两份的 key 一一对应，由 `src/locales.rs` 的用例核对：侧栏品牌名（`Panel::brand`）、首页概览的标题、说明、刷新按钮与指标名（`Home` 的 `DashboardContract`）、资源名（`Orders::localized_label` 与 `localized_plural_label`）、列名、字段名、输入框下的限制说明、列表汇总标签和 service 退回的失败文案（`ResourceError::translated`）；字段规则的失败文案来自 SDUI 内置目录。`src/i18n/mod.rs` 把两份 FTL 编译进唯一的 `static MESSAGES: LazyLock<Builtin>`，render 内外都从它取文案，`main` 只接这一处，组件里的 `ctx.t` 也取得到这些 key。协商出中文时整个后台都是中文：导航与页头是「订单」，新建页是「新建订单」，字段说明写明「必填，最多 40 个字符，只能用字母、数字、短横线（-）和下划线（_）」这类与校验规则一致的上限。

顶栏右侧的账户菜单是 Panel 的缺省菜单，示例不写 `Panel::topbar_item`：用户菜单的按钮显示用户的显示名，菜单头写成员角色，「账户」打开账户页（改资料、改密与两步验证），「退出登录」打开退出确认页；账户属于多个租户时左边另有租户切换器，按钮是当前租户的名称，选另一个租户打开切换确认页，页面写出当前租户，确认后进入该租户的 `/t/<tenant>/orders`，「返回后台」回到打开切换器时的那一页；退出确认页与账户页的「返回后台」同样回到原页，会话已过期时三者都先送去登录页，登录后回到原页。只属于一个租户时没有切换器，租户名写在菜单头。菜单在 render 期间不查库，显示名、角色与租户名称是 Panel 在 mount 时经 `FlyAccounts` 取得的 `ViewerProfile`，其中租户只取顶栏要列的几个。

租户后台用 `Panel::with_global_search()` 在账户菜单左边放全局搜索框，`Orders::global_search` 按引用号或标题匹配本租户未删除的订单，结果在「订单」一组里，回车打开订单详情；成员页与用户管理页没有实现 `global_search`，不参与搜索。另一个租户的人搜同一个引用号得到「没有结果」。

搜索框右边是通知中心的铃铛：`main.rs` 注册 `NotifyPlugin`（`Migrator` 把 `NotifyStore::migrations()` 排在最前），`with_panels` 回调用 `FlyPanels::notifications()` 取得 facade 发布的站内信数据面，交给 `Panel::database_notifications`。`db seed` 给每个种子账户写一条欢迎站内信（只选 `database` 通道，重复执行不再写；`src/seed.rs` 只存 `title_key`、`body_key` 两个目录 key，文案在 `src/i18n/` 的 `welcome-*`，中文界面显示中文），登录后铃铛带 1 条未读；点开是右侧抽屉，「查看」打开本租户的订单列表，「全部标为已读」后数字消失。应用里用 `ctx.notify(identity.uid(), n)` 发的、选了 `push` 通道的通知会让收件人打开着的后台页面立刻刷新未读数。

`/t/<tenant>` 是用 `Panel::dashboard` 注册的首页「概览」（`src/home.rs`），侧栏排在「订单」之前，订单列表结果页的「返回上一级」也落在这里。卡片「本租户订单」写本租户的订单数、金额合计与本人创建的订单数，三个数来自订单表上带租户条件的一条 `COUNT` 与 `SUM` 聚合查询（`Orders::summary`），订单行不读进进程，PostgreSQL、MySQL 与 SQLite 都按整数解码；金额与列表、详情同一个 `¥1,234.00` 写法，订单数链到订单列表；页脚写取数时间，浏览器按查看者的时区显示到分钟（脚本未执行时是 UTC），页头「刷新」重新读取。读取失败或超时时这块卡片说明读取失败并给出「重试」，读数不会显示成 0；订单数为 0 是真实读数，照常显示 0。

浏览器打开 `http://127.0.0.1:8080/account/login` 登录，示例账户都只属于一个租户，登录完成直接进入 `/t/<tenant>/orders`；未登录时浏览器打开某个后台地址会先转到登录页，登录后回到那个地址。

多进程运行时，每个进程的 `SERVER` 与 `FABRIC` 绑定、`KXED__FABRIC__SEEDS` 与 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` 的写法与 [`examples/livecell-cluster`](../livecell-cluster/README.md) 相同，`KXED__DATABASE__URL` 指向同一个文件，`KXED__APP__KEY` 取同一个值。示例注册了 `SecurityPlugin`，限流按进程计数，所以每个进程还要设 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=rate_limit`，否则集群里启动失败；要让各进程共用一个计数，改为启用 `security-redis`、注册 `RedisPlugin`，设 `KXED__REDIS__URL` 并设 `KXED__SECURITY__RATE_LIMIT__BACKEND=redis`（缺省 `memory` 不随注册的 plugin 改变）。session 由 `FlyAccountPlugin::seaorm` 存在共享库里，示例没有注册 `CachePlugin`，这两项不用改。

`database.url` 没有默认值。TOTP 加密密钥取显式的 `fly.accounts.totp_key` 或从 `app.key` 派生，两者都缺或格式不对时进程直接退出；只配 `totp_key` 时网页登录照常，但 JSON 两步登录签 challenge 要用 `app.key`，没有它时 dave 这类启用了 TOTP 的账户在 `/api/login` 得到 500 `app_key_missing`，所以示例按 `app.key` 运行。缺项时`config check` 预检同样报出，报错不回显配置值。`fly_tenant.seed_password` 也没有默认值，但只有 `db seed` 要它：不设时服务进程与其余命令照常运行，设了而不足 12 个字符时同样拒绝启动。`fly_tenant` 由 `#[derive(ConfigSection)]` 登记，预检总是读它；`database` 归 `SeaOrmPlugin`，`fly.accounts` 归 `FlyAccountPlugin::seaorm`，两者都直接注册，预检执行它们的判定。

这三项不给默认值：各进程各开一个默认库文件时，登录态、限流计数和订单按进程分裂而不报错；种子密码的默认值等于把凭据写进源码；各进程的 TOTP 密钥不同时，一个进程写入的密钥另一个进程解不开。

SQLite 只适合同一台机器上的多个进程。跨机器部署时把 `seaorm-sqlite` 换成 `seaorm-postgres` 或 `seaorm-mysql`，`database.url` 指向共享库，账户、认证记录与 session 随之落在那个库里，驱动 feature 同时带上认证与 session 存储的同名驱动，不用另开 `auth-*` 或 `session-*`；`src/db/` 的迁移不用改，迁移锁按数据库选取；换成 MySQL 后建表只保证串行，不随失败回滚，见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。

## 关键代码

- `src/main.rs`：Panel 文案目录、插件组装与 Panel 注册。全部 plugin 直接注册，`config check` 预检判定它们的实例级配置（上传上限、语言清单、CSP、TOTP 加密密钥）。`FlyAccountPlugin::seaorm` 同时承担 Session、Auth 与成员角色授权，审计 id 类型取 `audit.actor_id_type`；订单 Resource 要连上库才能构造，所以写在它的 `with_panels` 回调里，回调在 start 时拿到账户句柄与连接池，经 `LivecellRuntime` 句柄注册 Panel。`routes` 这类离线命令不执行 start，所以列出 `/account/*` 账户路由而不列出 Panel 页面。`auth.default_policy` 保持默认的要求登录，`/account` 下的账户路由由 `FlyAccountPlugin` 逐条登记为匿名路径，`config/auth.toml` 只把自助注册 `/api/signup`、JSON 登录的两条路由与浏览器自动请求的 `/favicon.ico`（示例不提供图标，`main.rs` 对它回 204；不写这条路由时它落进根路径运维 Panel 的租户详情页）登记为匿名，Panel 与其余新增路由（包括挂在 `/account` 下的）都要求登录。应用新增的 handler 里写 `ctx.require_role("admin").await?`，判的就是当前租户的成员角色。
- `src/login.rs`：JSON 两步登录的两条路由，经 `ctx.fly_two_factor()?` 做密码一步与 TOTP 一步，验过签发 bearer token。
- `src/home.rs`：首页的 `DashboardContract` 与一块 `DashboardWidget`，`load` 经 `Orders::summary` 按可信 viewer 取出类型化的读数（`Data` 是 `Summary` 加列表地址），`build` 用它同步组装 `StatWidget`。
- `src/db/`：`Migrator` 与迁移锁，notify 的三张表最前，账户表与设置表在订单表之前，订单明细表最后。
- `src/roles.rs`：业务租户的 `TenantRoles` 与运维角色名，成员页与用户管理页按它们判定。
- `src/impersonation.rs`：用户管理页「以此用户身份」的 `Policy<AuthPrincipal>`，在 `main.rs` 用 `App::policy` 登记：只给 ops 的 operator，目标不能是自己或运维租户的成员；账户句柄在 `with_panels` 回调里交给它。
- `src/ops.rs`：应用 plugin `OpsPanel`，在 start 时注册根路径的运维 Panel，`role_of` 经 `FlyAccounts::member_role_of` 读调用者的角色交给设置页。
- `src/settings.rs`：`#[derive(SettingsGroup)]` 声明的订单开票规则 `OrderSettings`，字段上的 `label_key` 与 `help_key` 是设置页标签与说明的目录 key。
- `src/tenants.rs`：根路径运维 Panel 的租户目录，`routes()` 返回 `ResourceRoutes::new("/")`，`access` 每次经 `FlyAccounts::member_role_of` 重读角色，只有 ops 的 operator 放行列表。
- `src/seed.rs`：`DemoSeeder`，写入种子租户、账户与成员关系，再给每个账户写一条欢迎站内信；`ctx.fly_accounts()?.admin()?` 取得 `FlyAdmin`，它的方法直接返回带状态码的 `AppErr`，应用自己的账户命令照这个写法逐步 `?`。
- `tests/commands/`：`migrate`（含 `migrate down`）、`db seed` 与 `fly` 命令的进程级用例，包括内存库上的拒绝、没有种子密码与没带 `--force` 时的 `db seed`。
- `src/orders/`：订单 `ResourceContract`，数据操作写成 `async fn`，校验与提交面由 `form()` 派生。
  - `store/`：全部带租户与行级条件的 SQL；SeaORM 的 `DbErr` 经 `From<DbErr> for ResourceError` 直接 `?`，约束冲突、记录缺失、确定未执行与结果未知分别显示。`src/orders/store/search.rs` 是顶栏全局搜索的取数，与列表同一个租户条件。
  - `form.rs`：表单字段与服务端二次校验；`draft` 按当前 viewer 跑字段上的同一组 `Rule`，经 `ResourceError::validate` 把全部不合格字段一次退回表单。
  - `lines/`：订单明细实体与 `RelationPages` 关联页，读写各用一个 `HasMany`，写入的上级条件带行级规则。

## 测试

```bash
cargo test --locked -p kxed-example-fly-tenant
cargo xtask fly-cluster
cargo xtask browser-regression
```

第一条含 `tests/commands/` 的进程级命令用例，以及需要本机 Chrome 的 `src/tests/browser.rs`：没有 Chrome 时这条用例 panic 而不跳过，Chrome 不在默认位置时用 `KXED_BROWSER_CHROME` 指定，查找顺序见 [Livecell 的浏览器测试驱动](../../docs/LIVECELL.md#浏览器测试驱动)。第二条用多个真实进程覆盖登录、TOTP、CRUD、行级授权、跨节点转发与 WebSocket 重挂，以及 SIGSTOP、SIGKILL 下的幂等，判据见 [RELIABILITY 的 C3](../../docs/RELIABILITY.md#c3-fly-多租户后台)；子命令与输出见 [xtask README 的 fly-cluster](../../tools/xtask/README.md#fly-cluster)。第三条迁移、写种子并启动本示例，再用真实 Chrome 跑 `plugins/livecell/engine/e2e/` 下以 `fly-` 开头的用例与 `dashboard-loading.test.mjs`；订单设置页的保存与读回、超出范围的取值不保存、版本冲突提示、非运维的 403 与 1440、375 宽下的布局在 `fly-settings.test.mjs`；模拟登录的确认、进入与退出落点，以及 1440、375 宽下模拟横幅与页面的间距和文字宽度在 `fly-impersonation.test.mjs`。

## 相关教程

- [Fly 教程](../../docs/FLY-GUIDE.md)
- [迁移与演示数据](../../docs/guide/20-migrations.md)
