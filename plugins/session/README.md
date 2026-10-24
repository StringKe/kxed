# kxed-plugin-session

`kxed-plugin-session` 把 Tower Sessions 接入 framework lifecycle 与 `HttpStage::Session`。应用可以直接依赖这个 package、选择内置 backend 或传入自定义 `SessionBackend`，不要求经过 `kxed` facade。直接使用 `kxed-core` 的 `PluginManager` 时要先注入进程拓扑，写法与 [kxed-plugin-cache](../cache/README.md) 相同，facade 自动注入。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-session = { git = "https://github.com/StringKe/kxed.git", features = ["storage-sqlite"] }
```

git 依赖的写法见[仓库 README 快速开始](../../README.md#快速开始)，PostgreSQL 与 MySQL 存储另需[依赖补丁](../../README.md#依赖补丁)。经 facade 使用时选 feature `session`，Redis 后端加 `session-redis`，数据库后端加任一 `seaorm-*`（同时编入 `SqlSessionStore`）。

应用写 `SessionPlugin::new()`，换后端只改配置 `session.backend`，代码不变：

| `session.backend` | 后端 | feature 与依赖 |
|---|---|---|
| `memory`（缺省） | 带自动 record expiry 的进程内 `MemorySessionStore` | 总是编入 |
| `redis` | `RedisSessionStore`，复用 `RedisPlugin` 的连接池；缺连接池时预检与启动报 `session.backend = "redis" requires redis.url: register RedisPlugin and set redis.url` | `storage-redis`（facade 为 `session-redis` 或 `cluster-backends`） |
| `database` | `SqlSessionStore`，建在已注册的 `SeaOrmPlugin` 连接的库上，start 时建 `kxed_session_records` 表；没注册 `SeaOrmPlugin` 时预检与启动报 `session.backend = "database" requires SeaOrmPlugin` | `storage-sqlite`、`storage-postgres` 或 `storage-mysql`；经 facade 为 `session` 加任一 `seaorm-*`，它导出 `SeaOrmPlugin` 并打开同名 session 存储 |

注册了 `RedisPlugin` 或 `SeaOrmPlugin` 不会改变后端，要共享 session 必须显式写 `redis` 或 `database`。不经配置的入口只有两个，自带 store、不读 `session.backend`：`SessionPlugin::sql(store)` 用应用自己构造的 `SqlSessionStore`（不经 `SeaOrmPlugin` 管理的连接，不经 facade 的场景），`SessionPlugin::backend(backend)` 用任何自定义 `SessionBackend`，不额外要求 `Clone`；与它们同时写 `session.backend`（含 `memory`）时预检与启动失败。内嵌 session 的组合 plugin（例如 `FlyAccountPlugin::seaorm`）固定使用数据库 store，`session.backend` 只能不写或写 `database`，写 `memory` 或 `redis` 时预检与启动失败。

plugin 在 startup 把 backend 放入共享的 `SessionRecords` adapter，route graph clone 只增加 `Arc` 引用计数。在 `storage-redis` feature 下，plugin 对 `RedisPlugin` 只声明排序软边（`after::<RedisPlugin>()`），不要求 `RedisCapability`；`RedisSessionStore` 复用已建立的官方 Redis pool。

`SessionPlugin::sql` 的 store 由应用建表与构造：

```rust
use kxed_plugin_session::{SessionPlugin, SqlSessionStore};

async fn sessions(database: sea_orm::DatabaseConnection) -> Result<SessionPlugin, Box<dyn std::error::Error>> {
    SqlSessionStore::migrate(&database).await?;
    let store = SqlSessionStore::new(database).await?;
    Ok(SessionPlugin::sql(store))
}
```

`migrate` 建 `kxed_session_records` 表与 `expires_at` 索引、[会话锁](#会话锁)的 `kxed_session_leases` 表与 `expires_unix_ms` 索引，可以和业务迁移放进同一个事务。表与索引都已存在时它只读目录、不执行 DDL；缺结构时 PostgreSQL 在带 5s `lock_timeout` 的事务里建，写事务持锁超过上限时启动失败，不排在锁队列里阻塞后续 session 写入。create 前顺带清理两张表各至多 64 条过期行，每次 create 因此多两次 DELETE 往返；清理失败计入 `kxed_session_sweep_failure_total`，warn 按进程每 10 秒至多一条，字段 `suppressed` 是其间省略的次数，这次 create 照常写入。save 只改写未过期的行，logout 之后晚到的保存不会让 session 复活。共享数据库按 `Shared` 处理；内存 SQLite 按 `ProcessLocal` 处理（`is_process_local()` 为真，`session.backend = "database"` 按 `database.url` 判定），集群中未在 `fabric.allow_process_local` 列出 `session` 时启动失败。

`SessionBackend` 是字节级接口：`create` 只在键不存在时写入并返回是否成功，`save` 覆盖，`load(key, max_bytes)` 返回 `Missing`、`Oversized` 或原始字节 `Encoded`，`delete` 删除；`supports_lease`、`try_lease` 与 `release_lease` 是[会话锁](#会话锁)的可选租约原语，缺省不支持。写入参数 `StoredRecord` 带编码后的字节、到期时间与 `SessionClass`。record 的 JSON 编码、解码和大小门禁都在 `SessionRecords` 里完成，backend 不接触 `Record`。

backend 收到的键是 `SessionKey`：cookie 里 session id 的 SHA-256 摘要，文本形式是 64 位小写十六进制，与 token 只存摘要同一口径。`SessionRecords` 在调用 backend 前算出它，编码后的字节里 `id` 固定写 0，读出时填回 cookie 带来的 id。SQL 表的 `id` 列、Redis 键名和自定义 backend 因此都只见到摘要，读库或备份外流时拼不出可用的 cookie，`plaintext` 模式也一样。`SessionRecords` 实现 Tower Sessions 的 `SessionStore`，`SessionRecords::new(backend)` 使用默认上限，可直接交给 `Session::new` 在 handler 之外读写同一个 backend。`SessionBackend` 的四个必需方法与可选的租约方法都写成 `async fn`（`supports_lease` 除外）。

`kxed::plugins::session` 只是同一 package 的便利 re-export。

Plugin start 同时发布 `SessionReader`，handler 与长连接用 `AppCtxSession` 的 `ctx.session_reader()?` 取得（facade prelude 在 `session` feature 下引入）。`read(session_key, key)` 按 `SessionKey` 从同一受容量约束的 store 读取未过期记录里的一个值，记录不存在或到期返回 `None`。长连接没有 cookie 原值，用认证记录里存的 `SessionKey` 重新确认 session 是否仍有效，不必沿用 upgrade 时的身份快照。该句柄不创建、延长或恢复 session；读错误必须拒绝依赖此身份的操作。

## Config

| key | default | contract |
|---|---:|---|
| `session.cookie.name` | `id` | 1..=128 bytes 的 HTTP cookie token |
| `session.cookie.domain` | `null` | 最多 253 bytes 的 canonical DNS labels，不接受前导或结尾 `.` |
| `session.cookie.path` | `/` | 最多 1024 bytes 的绝对 cookie path |
| `session.cookie.same_site` | `strict` | `strict`、`lax` 或 `none` |
| `session.cookie.secure` | `true` | `SameSite=None` 时必须为 `true` |
| `session.cookie.http_only` | `true` | 是否禁止 JavaScript 读取 cookie |
| `session.cookie.protection.mode` | `plaintext` | `plaintext`、`signed` 或 `private` |
| `session.cookie.protection.key` | `null` | 不写时从 `app.key` 按用途 `session cookie` 派生，随 `app.previous_keys` 轮换；写了就只用它。标准 base64、不含空白、不超过 4096 字节，解码后至少 64 字节，否则 section 校验失败，`config check` 预检同样拒绝；`mode` 为 `signed` 或 `private` 而它与 `app.key` 都没配时，预检与启动给出同一条错误；集群内必须一致 |
| `session.cookie.protection.previous_keys` | `[]` | 显式 key 轮换前用过的 key，至多 8 把，只用于验证；格式同 `session.cookie.protection.key`，没有显式 key 时写它被拒绝 |
| `session.expiry.kind` | `on_inactivity` | `on_session_end`、`on_inactivity` 或 `at_unix_timestamp` |
| `session.expiry.duration` | `24h` | inactivity expiry 的闲置时长，范围 `1s`..=`1year` |
| `session.expiry.unix_timestamp` | `null` | 只在 `kind=at_unix_timestamp` 时接受，必须位于未来一年内 |
| `session.max_record_bytes` | `16384` | 每条 serialized `Record` 为 `256..=1048576` bytes |
| `session.backend_timeout` | `5s` | 每次 backend 调用（create、save、load、delete）的期限，范围 `1ms`..=`5m`，内置与 custom backend 一律适用 |
| `session.memory.max_entries` | `12288` | Moka memory store 已登录池的 record 数为 `1..=1000000` |
| `session.memory.max_anonymous_entries` | `4096` | Moka memory store 匿名池的 record 数为 `1..=1000000` |
| 内存预算 | `(12288 + 4096) × 16384` | `(max_entries + max_anonymous_entries) × session.max_record_bytes` 不超过 `268435456`（256 MiB），默认恰好用满，调大一项要同时调小另一项；只对 `SessionPlugin::new()` 选中 memory 时检查，预检同样报出 |
| `session.anonymous.ttl` | `1h` | 匿名 record 在任何 backend 中的存活上限，范围 `1s`..=`1year` |
| `session.always_save` | `false` | 未修改 record 是否也写回并刷新 cookie |
| `session.backend` | `memory` | `memory`、`redis` 或 `database`，见上文；只对 `SessionPlugin::new()` 生效，`sql` 与 `backend` 要求保持 `memory`，写别的值预检与启动失败 |

时长取 humantime 文本，例如 `500ms`、`30m`、`24h`；整数或旧的 `backend_timeout_ms`、`anonymous.ttl_seconds`、`expiry.seconds` 在 section 解析期报错。`1year` 按 365.25 天计。

`session.expiry` 与 `session.cookie.protection` 的随附字段必须与各自的 `kind` 和 `mode` 匹配：`expiry.unix_timestamp` 只在 `kind=at_unix_timestamp` 时接受，两个子树里任何拼错的 key 都在 section 解析期报错，不被静默忽略。

绝对 expiry 必须位于 startup 之后一年内。`__Secure-` cookie 强制 `secure=true`；`__Host-` cookie 还强制 `path=/` 且禁止 domain。signed 与 private key 使用标准 Base64，encoded material 最多 4096 bytes，decoded key 至少 64 bytes。无效 key 在 HTTP transform 注册前失败，错误不会输出 secret。

`plaintext` cookie 只携带随机 opaque session id，session data 始终保存在 server-side store。需要 cookie 完整性或机密性时使用 `signed` 或 `private`。默认同时启用 `Secure`、`HttpOnly` 与 `SameSite=Strict`。

签发只用当前 key（显式 `session.cookie.protection.key`，或 `app.key` 的派生 key）；请求带来的 cookie 当前 key 验不过、某把旧 key（`session.cookie.protection.previous_keys`，或 `app.previous_keys` 的派生 key）验得过时，plugin 在 session 层读取 cookie 之前把它换成当前 key 重签的值，并在同一响应里下发新 cookie。按 crypto README 的三步轮换 `app.key` 时登录态不中断；旧 key 删除后，期间没有访问过的浏览器带着旧 cookie 回来按新 session 处理。

## 持久期限

`persist_until(&session, until)` 让这个 session 的 record 与 cookie 存活到 `until`：到期时刻写进 session 数据的 `kxed.session.persist_until`，之后每次修改并保存 session 的请求在保存前按它恢复期限，`Max-Age` 不缩回 `session.expiry`；session 被 `clear` 或 flush 后回到缺省期限。`kxed-plugin-auth` 的「记住我」登录用它。

## 闪存与表单回显

闪存是只保留到下一次请求结束的值，对应 Laravel 的 `session()->flash`。`session.flash(key, value)` 写入，`session.take_flash::<T>(key)` 读出并删除，上一次请求与本次请求写入的都读得到。session layer 在每个请求结束、保存之前清掉上一次请求留下且本次没读的闪存，本次写入的留到下一次请求。只有读写过 session 的请求才算一次：不碰 session 的请求（静态文件、健康检查、没有取 `Session` 的接口）不载入 record，也不清闪存，所以重定向之后浏览器顺带发出的这类请求不会吃掉提示。闪存存在 session 数据的 `kxed.session.` 保留键下，计入 `session.max_record_bytes`，超限时与其他 session 写入一样返回 500 且不下发 cookie，计入 `kxed_session_record_reject_total{operation="write"}`。返回 5xx 的请求不保存 session，闪存也不清。

表单校验失败后先重定向再显示（Laravel 的 `back()->withErrors()->withInput()`）用 `session.flash_input(&input, &error)`：`input` 是表单原输入，`error` 是带字段错误的 `AppErr`，通常是 `validation_error(&report)` 的返回值。重定向到的页面用 `session.take_input::<T>()` 取回 `Option<FlashedInput<T>>`，`input` 是原输入，`errors` 是字段名到错误文案列表的 map，与 422 响应体的 `fields` 同形，两者交给模板回填输入框与列出错误。它也是闪存，规则同上；闪存名 `kxed.input` 归它使用，`kxed.` 开头的闪存名保留给框架。

密码不进 session（对应 Laravel 的 `$dontFlash`）：名字含 `password` 的字段（不分大小写，嵌套对象与数组里的同样处理，例如 `password`、`password_confirmation`、`current_password`、`newPassword`）在写入前排除，原值不会以明文落进 Redis 或 SQL，也不会被回填到页面。其他敏感字段用 `session.flash_input_except(&input, &error, &["card_number"])` 一并排除，密码类字段仍然排除。排除的字符串字段存成空串，`take_input::<T>()` 用同一个 `T` 仍能读回，模板里对应输入框为空；数字、布尔等其他类型的排除字段直接去掉，`T` 里对应字段要写 `#[serde(default)]`。字段错误照常保留。

```rust
use axum::response::Redirect;
use kxed_core::{AppErr, Form, StatusCode};
use kxed_plugin_session::{FlashedInput, Session};

#[derive(serde::Deserialize, serde::Serialize)]
struct Signup {
    username: String,
}

async fn submit(session: Session, Form(input): Form<Signup>) -> Result<Redirect, AppErr> {
    if input.username.len() < 3 {
        let error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid input").with_field_error("username", "length is lower than 3");
        session.flash_input(&input, &error).await?;
        return Ok(Redirect::to("/signup"));
    }
    session.flash("notice", "welcome aboard").await?;
    Ok(Redirect::to("/"))
}

async fn signup_page(session: Session) -> Result<String, AppErr> {
    let flashed: Option<FlashedInput<Signup>> = session.take_input().await?;
    Ok(match flashed {
        Some(FlashedInput { input, errors }) => format!("{} {:?}", input.username, errors.get("username")),
        None => String::new(),
    })
}
```

## 会话锁

同一个 session 的并发请求各自载入 record、各自保存，后保存的覆盖先保存的。需要串行的路由挂 `session_block(lease_duration, wait)`（对应 Laravel 的 `Route::block`）：带 session cookie 的请求先在 backend 上以这个 session 的 `SessionKey` 取租约，取到才进入 handler，没有 cookie 的请求拿到新 id，不与任何请求共享 record，直接放行。租约在 session 层保存 record 之后才释放，下一个请求读到的是上一个请求保存后的 record；外层（例如认证）在取到租约之前已经载入过 record、本次还没改动时，取到租约后重新载入一次。

| 情形 | 结果 |
|---|---|
| `wait` 内没取到租约 | 429，code `session_busy`，`Retry-After: 1`，handler 不执行 |
| 取或放租约时 backend 出错或超过 `session.backend_timeout` | 取租约失败为 503 `session_unavailable`；释放失败只记 `kxed_session_backend_error_total{operation="release"}` 与限频 warn，租约到期后自动失效 |
| handler 运行超过 `lease_duration` | 租约到期失效，同一 session 的下一个请求不再等它；租约不续期，`lease_duration` 要大于该路由最长的处理时间 |
| 请求被 `server.http.handler_timeout` 取消、handler panic 或响应阶段保存失败 | 另起任务释放租约，不必等到期 |
| 本 App 的路由上有 `session_block` 而 backend 不支持租约 | 启动失败，错误写出 backend 类型；判定只看本 App 的路由图，同一进程里其他 App 的路由不影响。`route_service`、`nest_service` 挂入的 service，以及已经 `.with_state(..)`、再经 `merge_axum` 或 `App::axum_router` 挂入的 axum Router 端点，在交给 App 之前已经建好，启动时看不到，经过它的请求返回 500，handler 不执行，日志写出同一条原因 |
| 组与路由各挂一层，同一请求经过两层 `session_block` | 内层认出外层已为本请求持有同一 session 的租约，直接放行，不重复取 |
| handler 用同一个 session cookie 再发 HTTP 请求给本应用（子请求）且目标路由也挂了 `session_block` | 子请求是另一个请求，要等外层请求释放租约，外层又在等子请求返回：子请求等满它的 `wait` 后 429 `session_busy`。这类调用改为直接调用函数，或让目标路由不挂 `session_block` |
| `lease_duration` 为 0 或任一时长超过 1 小时 | `session_block` panic；写在 `App::routes` 闭包里时成为启动错误 |

等待按 10ms 起、倍增到 200ms 的间隔轮询，不占连接。三个内置后端都支持租约：`MemorySessionStore` 存在进程内（memory 后端本来就只在单进程内共享 session）；`RedisSessionStore` 用键 `kxed:session_lease:<SessionKey>`，`SET NX PX` 只发一次，释放用比对 owner 再删除的 Lua 脚本，先按 SHA-1 发 `EVALSHA`，服务端没有缓存这段脚本（重启、`SCRIPT FLUSH`、Cluster 里另一个节点）回 `NOSCRIPT` 时改发一次 `EVAL`，这些键不在 `session stat` 的 `kxed:session:*` 扫描范围内；`SqlSessionStore` 用 `kxed_session_leases` 表（`id`、`owner`、`expires_unix_ms`），按应用时钟判定到期，过期行随 create 前的清理分批删除。自定义 `SessionBackend` 要支持时实现 `supports_lease`（返回 `true`）、`try_lease(key, owner, lease_duration)` 与 `release_lease(key, owner)`：`try_lease` 只在没有未到期租约时占用并返回 `true`，`release_lease` 只删 `owner` 自己的租约。

```rust
use kxed_core::AppErr;
use kxed_plugin_session::{session_block, Session};
use std::time::Duration;

async fn add_to_cart(session: Session) -> Result<String, AppErr> {
    let count = session.get::<u64>("cart_items").await?.unwrap_or(0) + 1;
    session.insert("cart_items", count).await?;
    Ok(count.to_string())
}

let router = axum::Router::<()>::new().route(
    "/cart",
    axum::routing::post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5))),
);
```

## Record 与 memory 边界

所有内置或 custom backend 都经过 `SessionRecords`。create 与 save 把 record 编码成 JSON，写入缓冲超过 `session.max_record_bytes` 时立即停止，返回 store encode error，Tower Sessions 将请求转换为 `500` 且不发送 session cookie；写入 backend 的字节就是被计量的字节。load 把上限交给 backend，backend 只按原始字节长度判断超限，超限时返回 `Oversized` 而不返回内容；`Encoded` 结果超过上限同样按超限处理，超限记录从不进入解码。adapter 从 backend 删除超限记录并按 session 不存在处理，Tower Sessions 随后为该请求换发新 session id；删除失败时返回 store error。这样收紧 `session.max_record_bytes` 或滚动升级期间上限不一致时，受影响用户丢失旧 session 数据但可以重新登录，不会在 record 到期前持续失败。JSON 解码失败的记录（存储损坏或格式不兼容）同样按 session 不存在处理：adapter 先删除该记录，再记一条不含记录内容的 `warn` 日志，请求获得新 session id；删除失败时返回 store error。

只有 backend 本身不可用才让请求失败为 `503`：`SessionRecords` 给每次 backend 调用加 `session.backend_timeout` 期限，超时即丢弃调用 future 并按 backend 错误处理，所以 custom backend 不必自带期限，但必须能在任意 `.await` 点被取消；`SessionRecords` 记下本次请求里 backend 返回的错误或超时，session 层外侧的中间件把这类请求的 `500` 改成带 `Retry-After: 1` 的 `503`，包括 Tower Sessions 在响应后保存失败时换上的空 `500`，以及 handler 读取 session 失败后自行返回的 `500`。这种响应不下发 cookie，handler 已轮换 id 的情况除外，见下一段。

backend 错误按进程每 10 秒至多记一条 `warn`（`session backend call failed`，字段 `operation`、`kind` 与期间省略的次数 `suppressed`，不写错误文本；超时的 `kind` 为 `timeout`）。Tower Sessions 自身另有两类不限频的 `error` 日志，每次 backend 失败都会出现，plugin 无法关闭：target `tower_sessions_core::session` 来自 `Session` 读写方法上的 `#[tracing::instrument(err)]`（tower-sessions-core 0.15.0 仍保留），handler 或认证层每次 `get`、`insert`、`save` 等调用失败各写一条；target `tower_sessions::service` 是响应阶段保存失败的 `failed to save session`。需要时在应用的 tracing 过滤里按这两个 target 降级，例如 `EnvFilter` 写 `tower_sessions_core::session=off,tower_sessions::service=off`，plugin 的限频 `warn` 与 backend 错误计数不受影响。

同一请求里某个 id 的 load 已失败时（包括读出超限或无法解码的记录后删除失败），`SessionRecords` 对该 id 的后续 load 直接返回错误，不再调用 backend，也不再计入 backend 错误，多个 guard 读同一个 cookie session 时请求只等一次 `session.backend_timeout`；每次失败的读取仍各写一条 `tower_sessions_core::session` 日志。`RedisSessionStore` 用 `GETRANGE key 0 max_bytes` 读取，最多取回上限加一字节，超大值不会整条进入进程内存。

Tower Sessions 对 5xx 响应不保存 session，也不发送 cookie。handler 可能在返回 5xx 前已经调用 `cycle_id` 并保存了新 id，此时旧 id 已从 store 删除。这种情况下 plugin 仍按原状态码返回，同时照常下发新 id 的 cookie。handler 成功后 Tower Sessions 在响应阶段再次保存失败、请求变成 `503` 时同理：新 id 在 handler 内已创建成功，plugin 在 session 层之前把它写进 cookie jar，jar 对任何响应都写出，所以这个 `503` 仍带新 id 的 cookie。kxed host 的 `server.http.handler_timeout` 到期时 handler 与 session 层都被取消，plugin 在请求开始时向 host admission 放进请求扩展的 `kxed_core::DeadlineSetCookie` 登记取值函数，到期时新 id 已创建成功，host 返回的 `504` 就同样带上新 id 的 cookie。浏览器因此不会停在已删除的旧 id 上，同一 cookie 上其他 guard 的登录不受这次失败影响。

`Session::cycle_id` 在新 id 创建之前就删除旧 id，新 id 的 create 随后失败时 session 既没有可下发的新 id，旧 id 也已不存在。需要旧 id 撑到新 id 落盘的调用方改用 `cycle_id_keep_old(&session)`：它同样换新 id，但旧 id 不删除并作为返回值交回，调用方在 `save` 成功、依赖旧 id 的数据迁移完成后再调用 `SessionReader::delete(old)`。`save` 失败时旧 id 与其数据原样保留，handler 据此返回 5xx 时不下发 cookie，浏览器继续使用旧 cookie；handler 吞掉错误并返回成功时，Tower Sessions 会在响应阶段创建新 id，未迁移的数据随旧 id 失效。`kxed-plugin-auth` 的登录、`cycle_session` 与换租户都按这个顺序轮换。

`RedisSessionStore` 的 key 是 `kxed:session:<SessionKey>`，值是 record 的 JSON，按 record 到期时间 `EXAT` 过期；`save` 只覆盖仍存在的 key，logout 删除后晚到的保存不会恢复 session。create 只发一次 `SET NX`，不让 fred 在重连后重发：已写入但回复丢失的命令重发会得到 nil，调用方按 id 冲突换 id 重写，前一条就成了无人引用的记录。断连时 create 按后端不可用返回 503。`tower-sessions-redis-store` 写入的无前缀 MessagePack 值不再读取，升级后原有 Redis session 全部失效，用户重新登录。

## 已登录与匿名 record

`SessionClass` 把 record 分成 `Authenticated` 与 `Anonymous`：session 数据里 `kxed.session.authenticated` 为 `true` 的是已登录记录，其余都是匿名记录。认证方在确认登录后调用 `mark_authenticated(&session)`，该 session 上不再有任何登录时调用 `clear_authenticated(&session)`；`is_authenticated(&session)` 读取当前标记。`kxed-plugin-auth` 在 cookie 登录、换租户和改绑时维护这个标记，最后一个 guard 退出时整个 session 被 flush。`kxed.` 开头的 key（`kxed.session.`、`kxed.auth.` 与 `kxed.csrf`）保留给框架，应用数据不得使用。

匿名 record 在任何 backend 中最多存活 `session.anonymous.ttl`，取它与 `session.expiry` 算出的到期时间中较早的一个；到期后该 cookie 按新 session 处理。已登录 record 只受 `session.expiry` 约束。

进程内后端 `MemorySessionStore` 为两类 record 各建一个 LRU 池，容量分别是 `memory.max_entries` 与 `memory.max_anonymous_entries`。匿名池满时只淘汰最久未访问的匿名 record，未认证客户端批量新建 session 不会挤掉已登录用户；record 登录或登出后在同一 id 下换池。两个池都在满载时写入新记录，已下发的 cookie 不会读不到自己的记录；Moka 根据每条 record 的到期时间清除过期项，不使用 Moka 默认的 TinyLFU 准入。`MemorySessionStore` 是单进程非持久 backend，还要求 `(memory.max_entries + memory.max_anonymous_entries) * session.max_record_bytes <= 268435456`，限制可驻留的逻辑 payload 上界。Redis 与 custom backend 不读取 `memory.*`，但执行同样的大小门禁与匿名存活上限。匿名池被刷满时，正在登录页填写表单的访客可能丢失 CSRF token 并需要重新提交；面向公网的部署仍应在入口对新建 session 的路由限流。

## CSRF token

`SecurityPlugin` 的 CSRF 是无状态判定（Fetch Metadata 加 Origin），见 [SECURITY.md](../../SECURITY.md#http-与-websocket-默认防线)。需要 token 型校验时（不注册 SecurityPlugin、要支持不发 `Origin` 的旧浏览器，或想在 Origin 判定之外再加一层），用本 plugin 的同步器令牌：token 存在 session 的 `CSRF_SESSION_KEY`（`kxed.csrf`）下，提交回来后按常量时间比较。

| API | 行为 |
|---|---|
| `CsrfToken` extractor、`csrf_token(&session)` | 返回本 session 的 token（32 个随机字节的十六进制，64 个字符），没有时生成并写入；同一 session 内重复调用得到同一个值 |
| `RequireCsrfHeader` extractor | 读 `X-CSRF-Token` 头（常量 `CSRF_HEADER`）并校验，用于脚本发起的写请求 |
| `verify_csrf(&session, submitted)` | 校验表单字段等其他来源提交的 token；session 里没有 token 时同样拒绝，不顺手生成 |

失败转成 `AppErr`：缺 token、长度不对或不一致是 403，code `csrf_token_mismatch`；session store 不可用或系统随机源失败是 `CsrfError::Unavailable`，503，code `csrf_unavailable`。路由所在应用没有注册 SessionPlugin 时两个 extractor 返回 500。

跨源前端经 CORS 发 `X-CSRF-Token` 时，`SecurityPlugin` 的预检响应必须列出这个头。`security.cors.allow_headers` 默认包含 `x-csrf-token`；自定义这个列表时写出的值整体替换默认列表，必须保留 `x-csrf-token`，否则浏览器在预检阶段拦下带 token 的写请求，见 [Security 配置](../security/README.md)。

```rust
use kxed_core::{AppErr, Form};
use kxed_plugin_session::{verify_csrf, CsrfToken, RequireCsrfHeader, Session};

async fn edit_page(CsrfToken(token): CsrfToken) -> String {
    format!(r#"<form method="post"><input type="hidden" name="csrf" value="{token}"></form>"#)
}

async fn submit(session: Session, Form(form): Form<std::collections::HashMap<String, String>>) -> Result<&'static str, AppErr> {
    verify_csrf(&session, form.get("csrf").map(String::as_str).unwrap_or_default()).await?;
    Ok("saved")
}

async fn api_write(_: RequireCsrfHeader) -> &'static str {
    "saved"
}
```

`kxed-plugin-auth` 登录时轮换 session 并丢弃匿名阶段写入的数据（见 [认证合同](../../docs/AUTH.md)），token 随之作废：登录前渲染的表单在登录后提交返回 403，页面要重新取 token。匿名池被刷满时同理，见上一节。

## Metrics

Plugin start 发布 `SessionMetrics`。`render_metrics()` 输出下表四个 family，零值也输出；启用 kxed facade 的任一 session feature 时固定 renderer 把它写进 `/metrics`。

| 指标 | 计入条件 | 不计入与读取方式 |
| --- | --- | --- |
| `kxed_session_evict_total` | 进程内 `MemorySessionStore` 已登录池因容量淘汰 session | 不含到期与显式删除；直接使用 `MemorySessionStore` 时读 `MemorySessionStore::evict_total()` |
| `kxed_session_anonymous_evict_total` | 同一 `MemorySessionStore` 的匿名池因容量淘汰 session | 不含到期与显式删除；直接使用 `MemorySessionStore` 时读 `MemorySessionStore::anonymous_evict_total()` |
| `kxed_session_record_reject_total{operation}` | `SessionRecords` 的拒绝：`operation="write"` 是 create 或 save 超过 `session.max_record_bytes`；`operation="load"` 是 backend 按原始字节报告超限 record 并被删除 | `record_write_reject_total()` 与 `record_load_reject_total()` 分别读取 |
| `kxed_session_backend_error_total{operation}` | backend 调用返回的错误与超过 `session.backend_timeout` 的调用，`operation` 为 `create`、`save`、`load`、`delete`，或 `session_block` 取租约的 `lease` 与释放租约的 `release`；经 `SessionReader` 的读取同样计入 `load` | 编码失败与大小拒绝不计入；`backend_error_total(SessionBackendOperation::Load)` 这样按枚举读取单项 |
| `kxed_session_sweep_failure_total` | 进程内任一 `SqlSessionStore`（含 `session.backend = "database"` 与 `FlyAccountPlugin::database` 内部构造的）在 create 前清理过期行失败，这次 create 照常写入 | 不随 store 区分；`SessionMetrics::sweep_failure_total()` 读取 |

Moka 在后续读写的维护步骤里结算淘汰，两个淘汰计数随之推进。Redis、SQL 与自定义后端的淘汰由各自 backend 负责，这两个计数保持 0。

SessionPlugin 不探测 backend，也不改 readiness：Redis 后端的连接由 RedisPlugin 的 readiness 覆盖，SQL 与 `backend` 的连接由提供它的应用或 plugin 负责。backend 故障让所有共用该 backend 的实例同时 503，摘流量不能恢复。请求级 503 由 `kxed_session_backend_error_total` 经 `deploy/observability/prometheus-overload.yaml` 的 `KxedAuthSessionStoreFailing` 告警发现。

## N>1 下的进程内 store

Plugin start 发布 `SessionStoreScope`，handler 用 `ctx.session_scope()?` 取得。`locality` 按实际选中的后端决定：进程内 `MemorySessionStore` 与内存 SQLite 是 `ProcessLocal`，Redis 与共享数据库的 `SqlSessionStore` 是 `Shared`，`backend()` 的自定义后端是 `CallerDefined`，框架只判定 `ProcessLocal`。

| 时机 | `ProcessLocal` 且 `fabric.allow_process_local` 没有列出 `session` 时 |
| --- | --- |
| start 时 `ProcessTopology` 已 clustered（`fabric.seeds` 非空） | start 失败，错误指向 `session.backend = "redis"`、`session.backend = "database"` 与 `fabric.allow_process_local`；`sql` 传入内存 SQLite 时在 build 失败 |
| start 后才被远端成员加入 | 进程继续运行，readiness 不变；写一条 `tracing::warn`，`is_degraded()` 变为 `true`，`kxed_session_store_degraded` 变为 1 |

降级不摘 readiness，原因与 cache 相同；facade 的固定 renderer 把 `kxed_session_store_degraded` 写进 `/metrics`，`render_metrics()` 与 `idle_metrics()` 给出同一文本。

运维命令 `session stat` 输出后端实现类型与未过期的 session 数，数据来自 `SessionBackend::count`：SQL 后端是一条按 `expires_at` 过滤的 `COUNT(*)`；Redis 后端用 `SCAN` 遍历全部 `kxed:session:*` 键，轮数与库里的键总数成正比，Redis Cluster 逐个主节点扫描；自定义后端不实现 `count` 时数量为空。`ProcessLocal` 的 store 只在服务进程内存里，命令进程看到的是自己的空 store，命令按服务不可用拒绝执行。

## Ownership 与 lifecycle

Session plugin 不创建脱离 framework 的后台 task。成功 startup 后，HTTP pipeline 共同拥有 store；startup 失败会直接丢弃尚未发布的 transform 与 store。composition host 必须按 core lifecycle 合同先停止 HTTP admission 并释放 route graph，再关闭 PluginManager。Redis connection task 与 pool 的 health、drain 和 shutdown 由 `RedisPlugin` 负责，`after::<RedisPlugin>()` 负责 hook 排序。

handler 参数写本 crate 的 `Session` extractor（facade 为 `kxed::plugins::session::Session`），它包住 Tower Sessions 的 session，读写方法直接返回 `SessionError`，在返回 `AppErr` 的 handler 里直接 `?`：backend 故障为 503 `session_unavailable`，编解码失败为 500 `session_invalid`，原文不进响应。需要 Tower Sessions 的其他 API 时用 `session.inner()`：

```rust
use kxed_core::AppErr;
use kxed_plugin_session::Session;

async fn handler(session: Session) -> Result<String, AppErr> {
    let count = session.get::<u64>("count").await?.unwrap_or(0);
    session.insert("count", count + 1).await?;
    Ok(count.to_string())
}
```

Redis store 的签发、读回与 record 门禁是 ignored 测试：把 `KXED_TEST_SESSION_REDIS_URL` 指向专用 Redis 或 Valkey（含带密码的实例，本机实例与变量见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)），运行 `cargo test --locked -p kxed-plugin-session --features storage-redis -- --ignored --skip cluster::`。Redis Cluster 上的用例在 `tests/topology/`，由 `cargo xtask services rounds --sql pg --only redis-cluster` 重建 3 主 3 从的拓扑后运行：session 在集群上读写、服务端到期后换发新 session、`flush` 与 `SessionReader::delete` 撤销；`session stat` 的计数逐个主节点 SCAN，写入落在全部主节点时增量等于写入数；kill 持有记录的主节点后，同一个 cookie 读到复制过去的数据并继续写入，进程不重启。SQL store 的真实库用例读 `KXED_TEST_SESSION_DATABASE_URL`，需要 `storage-postgres` 或 `storage-mysql`，由 `cargo xtask services rounds --only session-sql` 运行。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-session --open` 生成。
