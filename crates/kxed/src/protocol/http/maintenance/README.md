# 维护模式

维护期间，业务 HTTP 路由和 WebSocket upgrade 回 503，运维端点照常应答。发布、迁移或排障时用它挡住用户请求，不必停进程。

## 用法

```bash
./app down --force --retry 60 --secret --message "Back at 14:00"
./app down --force --secret-stdin < maintenance-secret.txt
./app up
```

| 参数 | 作用 |
|---|---|
| `--retry <SECS>` | 503 响应的 `Retry-After`，缺省 60 |
| `--secret` | 生成 64 个十六进制字符的随机放行口令，输出的 `bypass` 字段给出一次放行路径 |
| `--secret-stdin` | 改为读入自选口令：终端上不回显地提示输入，否则取 stdin 的第一行；32 到 128 个字符，只含 `A-Z`、`a-z`、`0-9`、`-`、`_`；输出的 `bypass` 为空，不回写口令 |
| `--message <TEXT>` | 503 响应里的文案 |

口令不经 argv：命令行参数会留在 `ps`、shell history 与 `kubectl exec` 的审计日志里。`--secret` 与 `--secret-stdin` 只能选一个。

`down` 是破坏性命令，没有终端时要带 `--force`，此时 `--secret-stdin` 读 stdin 的第一行；终端上先确认，再提示输入口令。再次执行 `down` 会整体替换上一次的参数。`up` 结束维护，应用不在维护中时什么也不改。

浏览器打开 `/_kxed/maintenance/<SECRET>` 后得到 302 跳回 `/`，同时写入 `kxed_maintenance` cookie（`HttpOnly`、`SameSite=Lax`、`Secure`，不设过期），之后这个浏览器的请求照常进入应用。`app.url` 写明 `http://` 时 cookie 不带 `Secure`，本地 http 开发的浏览器才收得下。cookie 值由 secret 派生，不含 secret 本身；换一个 secret 再 `down`，旧 cookie 失效。口令错误时按普通维护请求回 503。

放行入口自带限流，按来源计：一个来源（IPv4 地址或 IPv6 /64）一分钟内在一个进程上错 10 次后，这个来源这一分钟里的放行入口请求回 429 `rate_limited`（带 `Retry-After`），正确口令也要等到这一分钟结束；别的来源不受影响，扫描器锁不住运维。来源与 handler 读到的 `ClientIp` 同一结论：注册 `SecurityPlugin` 且 `security.trusted_proxy.policy = "forwarded_headers"` 时按可信代理写的转发头还原，其余情况是连接对端。一个进程一分钟内最多记下 1000 个出过错的来源，计数表因此有界；记满后，这一分钟里没记下的来源打开放行路径都回 429（正确口令也一样），已记下、还没错满 10 次的来源照常比对口令，所以要用 1000 个不同来源才能挡住新来源，挡不住之前出过错的运维。这时要进站，等 `Retry-After` 后重试，或在入口代理上拦掉扫描来源。

共享控制行只存 cookie 值的 blake3 hash，不存 secret：能读 Task 存储的人既得不到放行路径，也算不出 cookie。放行路径只在执行 `down` 的终端输出一次，要再次分发时重新执行 `down --secret`。

## 响应

缺省响应是 JSON 错误：

```json
{"error":"maintenance","message":"Back at 14:00"}
```

状态码 503，带 `Retry-After`。没写 `--message` 时文案是 `the service is down for maintenance`。

要返回 HTML 页面时登记 `App::maintenance_page`，参数是 `--message` 的文案：

```rust
App::new().maintenance_page(|message: Option<&str>| {
    Html(format!("<h1>{}</h1>", message.unwrap_or("Down for maintenance")))
})
```

页面返回的状态码与 `Retry-After` 都会被改写成 503 和维护设定的秒数。每个 App 只能登记一次，重复登记时 `start` 失败。

## 范围

| 对象 | 维护期间 |
|---|---|
| 业务路由、静态文件挂载、未匹配的路径 | 503 |
| 同端口与独立端口上的 WebSocket upgrade | 503 |
| 已经建立的 WebSocket 连接 | 不断开 |
| `/healthz`、`/readyz`、`/metrics`、management 端口 | 照常应答，`/readyz` 保持 200 |
| Task、Cron、业务 TCP、业务 UDP | 照常运行 |

这一层套在 ErrorPages、Security、Session、Authentication、Authorization 与 ApplicationHooks 这些固定 pipeline stage 的外侧，所以维护响应不经过认证，也不会被换成 HTML 错误页，放行入口也不受 Security 限流约束，只有上面这道按来源计、计数表有上限的入口限流。secret 因此要求至少 32 个字符，N 个进程合计每分钟至多 10000×N 次猜测（1000 个来源各 10 次），一个来源至多 10×N 次。

## 状态来源与多进程

维护状态存在 Task 存储的共享控制行里，读写接口是 `ctx.tasks()?.maintenance()` 与 `set_maintenance(..)`，类型在 `kxed::maintenance`。代码里进入维护写成 `Maintenance::new().with_retry_after(60).with_message("..").with_bypass_secret(secret)?`，口令不合规时返回 `MaintenanceError::InvalidBypassSecret`，与 `down --secret-stdin` 同一条规则；`Maintenance::generate_bypass_secret()` 生成与 `down --secret` 相同的随机口令。类型放在独立命名空间而状态借用 Task 存储，是因为 Task 存储是框架里唯一已有的跨进程共享控制面。

没有打开 Task 存储时（应用没有 Task 声明与 durable 订阅，`tasks.storage.url` 也没有显式指向非缺省的 SQL 库或 Redis、Valkey），`database.url` 是 SQL 业务库（内存 SQLite 除外）就把维护状态写进它的共享控制表 `kxed_task_control`：启动时只建这一张表，不建 Task 表，全部进程照常共享；连不上业务库时启动失败。也没有业务库时，维护状态存在工作目录下的 `kxed-maintenance` 文件里，内容与控制行相同，文件不存在就是没有维护；刷新循环按同一间隔读这个文件。

- 维护 stage 订阅 `TaskService::maintenance_updates()`；队列控制的刷新循环每个 `tasks.storage.poll_interval`（缺省 100ms）读一次控制行并一并发布维护状态，`down` 或 `up` 之后在这个间隔内全部进程跟上，维护 stage 自己不读控制表。没有打开 Task 存储、维护状态在业务库 `database.url` 的控制表里时，刷新循环每秒读一次，不随 `tasks.storage.poll_interval`，全部进程在 1s 内跟上。
- N>1 部署只在任一处执行一次 `down`，所有共用这份 Task 存储或业务库的进程都会进入维护；命令输出的 `scope` 为 `shared`。两者都没有时只覆盖同一台机器、同一工作目录的进程，输出 `scope` 为 `local` 并写出文件路径；部署配置按多进程写（`fabric.seeds` 非空，或 `fabric.placement.expected_nodes`、`quorum` 大于 1）时 `down` 与 `up` 以 503（退出 69）拒绝执行，要给每个进程写同一个共享的 `database.url`（PostgreSQL、MySQL、TiDB）或 `tasks.storage.url`（另可用 Redis、Valkey）。命令进程启动前会清掉这些集群键，所以判定在清掉之前按部署配置做。
- 进程启动后第一次读取完成前，请求等待这次读取，刚执行过 `down` 的应用不会在重启后先放行一批请求。
- 读取失败时保持上一次的结论，第一次就失败时按未维护处理，存储故障不会让站点整体下线。
- Task 存储只在本进程内（显式内存模式或内存 SQLite）时，`down` 与 `up` 以 503（退出 69）拒绝执行，因为命令进程写不到服务进程读的那份存储；维护文件读写失败时回 503 `maintenance_unavailable`。
