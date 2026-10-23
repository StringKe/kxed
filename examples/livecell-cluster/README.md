# Livecell cluster

给要把 Livecell 页面跑在多个进程上的开发者：page 状态只在铸造它的进程内存里，浏览器却可以把后续请求打到任意一个进程。同一份代码在 `N=1` 与 `N>1` 下不变，只有配置不同。

## 演示的能力

- Pinned 归址转发：非 owner 节点把事件经 Fabric 交给 owner 执行，见 [Livecell 的状态位置与 Pinned 归址](../../docs/LIVECELL.md#81-状态位置与-pinned-归址)
- 跨进程扇出：`ctx.livecell()?.broadcast(topic, effect)` 与 `ctx.livecell()?.publish(..)` 送到别的进程上订阅了 topic 的 page，见 [跨节点透明代理与集群扇出](../../docs/LIVECELL.md#82-跨节点透明代理与集群扇出)
- 按收件人发会话通知：`ctx.livecell()?.notify(Uid::of(&guard, &user), ("info", ..))` 写进该用户在各进程上的会话，见 [事件之外通知用户](../../docs/LIVECELL.md#事件之外通知用户)；登录用户来自 Bearer JWT，见下文「登录用户」
- 三段式上传写全集群可读的共享目录或 S3 兼容对象存储，字节不过 mesh
- owner 被 SIGKILL 后用 store 快照重挂，见 [状态恢复](../../docs/LIVECELL.md#83-状态恢复)

页面组件与 [livecell-foundation](../livecell-foundation/README.md) 用同一套 schema 类型，这里另外做四件事：`mount` 订阅 `cluster:broadcast` topic；`UploadHandler` 写共享目录并签发上传 token，浏览器拿到 200 之前失败的上传经 `on_discard` 删掉已写的文件；注册 `AuthPlugin` 认 Bearer JWT；提供门禁用的 `POST /cluster-broadcast`、`POST /cluster-publish` 与 `POST /cluster-notify/{guard}/{user}`。

## 登录用户

`src/access.rs` 注册 `AuthPlugin`，以最高优先级写入 `auth.default_policy = "anonymous"` 与 JWT 的 issuer、audience（都是 `kxed-livecell-cluster`）：全部路由对匿名开放，带 `Authorization: Bearer <JWT>` 的请求是 guard `user` 下 `sub` 那个账户。JWT 默认关闭，设 `KXED__AUTH__JWT__ENABLED=true` 与 `KXED__AUTH__JWT__SECRET`（标准 Base64，至少 32 字节，全部进程取同一个值）后打开；`sub` 是十进制账户 id（`audit.actor_id_type` 的缺省）。各进程用同一把密钥验签，不需要共享的 token 或 session 存储。

装了 `AuthPlugin` 的页面绑定 `auth.default_guard`，匿名访问也一样：首屏带 `data-livecell-guard="user"`，浏览器 runtime 在每条消息的 `guard` 字段与上传的 `x-kxed-guard` 头里回显它，下文手动 curl 时照样带上。登录用户的 WebSocket 握手带同一个 `Authorization` 头。

## 示例自己的配置

三个键都在示例的 `livecell_cluster` 配置段（`src/config.rs`），来源与框架配置相同，写法见 [配置教程](../../docs/guide/08-config.md)：

| 键 | 环境变量 | 说明 |
| --- | --- | --- |
| `livecell_cluster.shared_dir` | `KXED__LIVECELL_CLUSTER__SHARED_DIR` | 全部进程可读写的上传目录，没有默认值 |
| `livecell_cluster.upload_token_secret` | `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` | 签上传 token 的密钥，至少 32 字节，全部进程取同一个值，没有默认值 |
| `livecell_cluster.broadcast_token` | `KXED__LIVECELL_CLUSTER__BROADCAST_TOKEN` | 三条门禁路由的 token；不设时这三条路由返回 `404`，部署模板不要设它 |

`shared_dir` 为空或 `upload_token_secret` 不足 32 字节时，`config check` 预检与启动报同一条错误，报错不含密钥内容。不给默认值的原因：相对路径会让每个进程各写自己的工作目录，上传返回成功而另一个进程读不到；各进程密钥不同时，一个进程签发的 token 在另一个进程验不过。

设了 `broadcast_token` 时三条路由只接受带 `x-cluster-token: <token>` 头的 POST（`Authorization: Bearer` 归 `AuthPlugin` 验 JWT），其他 POST 返回 `401`，GET 返回 `405`；`/cluster-notify/{guard}/{user}` 的请求体非空时作为通知文本；broadcast、publish 与 notify 失败时由 `ctx.livecell()?` 句柄按 `runtime_error_of` 给出与浏览器拿到的 Livecell 响应同一状态码（满载与归址不可用是带 `Retry-After` 的 503），响应体是脱敏后的固定文案。每次调用都触发全集群 relay 扇出，所以默认关闭。

## 手动运行两个进程

先编译一次，两个进程共用同一个二进制，避免两次 `cargo run` 争抢 target 锁：

```bash
cargo build --locked -p kxed-example-livecell-cluster
mkdir -p /tmp/kxed-livecell-shared
export KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET="$(openssl rand -hex 32)"
```

两个终端都要带上同一个 `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET`：在第一个终端生成后，把值复制到第二个终端再 `export` 一次。

Node A（第一个终端，仓库根目录）：

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18181 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:18191 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:18193 \
KXED__FABRIC__SEEDS=127.0.0.1:18194 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster
```

Node B（第二个终端，仓库根目录）：

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18182 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:18192 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:18194 \
KXED__FABRIC__SEEDS=127.0.0.1:18193 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster
```

每个变量都必须给：

- `KXED__LIVECELL_CLUSTER__SHARED_DIR` 与 `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` 见上一节；真实部署把共享目录换成对象存储、共享卷或集中数据库，见下文「对象存储上传」。
- `KXED__SERVER__HTTP__BIND` 的默认值是 `127.0.0.1:8080`，同机两个进程必须错开。示例没有注册业务 TCP、UDP 监听，不需要配它们。
- 两个 `FABRIC` 绑定与 `KXED__FABRIC__SEEDS` 互指，让两个进程发现彼此。
- `KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2` 是硬性要求：`fabric.seeds` 非空时必须声明集群规模，放置 quorum 取 `expected_nodes / 2 + 1`，这里是 2；缺它时启动失败，因为 quorum 为 1 时被隔离的进程会继续自认 owner。

浏览器打开 `http://127.0.0.1:18181/` 或 `http://127.0.0.1:18182/` 都能得到一个可用页面，各自由打开它的那个进程持有。

## 对象存储上传

`object-store` feature（选入 facade 的 `livecell-object-store`）注册 `ObjectStorePlugin` 并把上传换成 `LivecellPlugin::with_object_store_uploads()`：文件写进 S3 兼容存储，不再读 `livecell_cluster.shared_dir`。桶与凭据取自 `object_store.s3.*`，缺 bucket 时启动失败，键见 [配置参考](../../docs/CONFIGURATION.md)：

```bash
cargo build --locked -p kxed-example-livecell-cluster --features object-store
: "${KXED__LIVECELL__UPLOADS__TOKEN_KEY:?export one base64 secret of at least 32 bytes}"
KXED__OBJECT_STORE__S3__BUCKET=kxed-test \
KXED__OBJECT_STORE__S3__ENDPOINT=http://127.0.0.1:25900 \
KXED__OBJECT_STORE__S3__ALLOW_HTTP=true \
KXED__OBJECT_STORE__S3__ACCESS_KEY_ID=kxed-test \
KXED__OBJECT_STORE__S3__SECRET_ACCESS_KEY="${KXED_SERVICES_S3_SECRET_KEY:?set KXED_SERVICES_S3_SECRET_KEY}" \
KXED__SERVER__HTTP__BIND=127.0.0.1:18181 \
  target/debug/kxed-example-livecell-cluster
```

上面的地址是仓库根 `compose.yaml` 里 `storage` profile 的 rustfs，启动方式见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)。多进程时每个进程写同一个桶与 prefix，并导出同一个 `KXED__LIVECELL__UPLOADS__TOKEN_KEY`（配置键 `livecell.uploads.token_key`）：用 `openssl rand -base64 32` 生成一次后共用，否则一个进程签发的上传 token 在另一个进程验不过。Fabric 变量同上一节。

## 手动确认转发与重挂

等两个进程都收敛：

```bash
curl --fail --silent http://127.0.0.1:18181/metrics | grep '^kxed_fabric_live_nodes'
curl --fail --silent http://127.0.0.1:18182/metrics | grep '^kxed_fabric_live_nodes'
```

两条都应输出 `kxed_fabric_live_nodes 2`。然后从 Node A 取一份页面凭据，向 Node B 发事件：

```bash
attr() { printf '%s' "$1" | grep -o "$2=\"[^\"]*\"" | head -1 | cut -d'"' -f2; }
HTML="$(curl --fail --silent http://127.0.0.1:18181/)"
PAGE="$(attr "$HTML" data-livecell-page)"
CONNECTION="$(attr "$HTML" data-livecell-connection)"
CSRF="$(attr "$HTML" data-livecell-csrf)"
printf '%s\n' "$PAGE"

curl --fail --silent -X POST http://127.0.0.1:18182/_livecell \
  -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"user\",\"revision\":0,\"event_id\":\"e1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"
```

`$PAGE` 是 48 个十六进制字符，前 16 位是 Node A 的 pinned tag。POST 打在 Node B 上却拿回了 Node A 渲染的结果，这就是 Pinned 归址转发。放置面刚起来时可能返回 `503`，重试即可。

再把同一份凭据用在上传上，`x-kxed-revision` 取该 page 的当前 revision，上一次事件已经把它推到 1：

```bash
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell/upload \
  -H 'content-type: application/octet-stream' \
  -H "x-kxed-page: ${PAGE}" \
  -H "x-kxed-connection: ${CONNECTION}" \
  -H "x-kxed-csrf: ${CSRF}" \
  -H 'x-kxed-guard: user' \
  -H 'x-kxed-revision: 1' \
  -H 'x-kxed-upload-field: field%3Aavatar' \
  -H 'x-kxed-upload-name: avatar.png' \
  -H 'x-kxed-upload-type: image%2Fpng' \
  --data-binary 'cluster-upload-payload'
ls -l /tmp/kxed-livecell-shared
curl --fail --silent http://127.0.0.1:18182/metrics | grep '^kxed_livecell_forward_total'
```

共享目录里应出现 `<page token>-avatar.png`；Node B 的转发指标里 `operation` 为 `message`、`upload_auth` 与 `upload_commit` 的三条 `outcome="ok"` 都不为 0。

最后杀掉 Node A 观察重挂。用 SIGKILL，不要用 Ctrl-C：优雅退出走的是另一条路径。

```bash
kill -9 <node A pid>
```

等 3 秒以上（默认 `livecell.forward.gone_grace` 是 3s），再用旧凭据发一次事件：

```bash
curl --silent -X POST http://127.0.0.1:18182/_livecell \
  -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"user\",\"revision\":0,\"event_id\":\"r1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"
```

响应是 `{"kind":"remount",...}` 并回显 `"event_id":"r1"`。浏览器 runtime 收到它之后会抓当前 DOM 表单脏值、与服务端同步过的 `data-livecell-store` 快照合并，再发一次 `kind:"remount"`。手动模拟这一步：

```bash
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell \
  -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"user\",\"revision\":0,\"event_id\":\"r2\",\"kind\":\"remount\",\"target\":\"/\",\"updates\":[{\"path\":\"field:note\",\"value\":\"cluster-remount-note\"}]}"
```

响应体里是真正的 morph，带一个新的 48 hex `page`，前 16 位是 Node B 的 tag，并且 `cluster-remount-note` 回到了页面上。再发一次同样的请求会拿到同一个 token，不会铸出第二个 page。重挂能恢复与不能恢复的内容见 [Livecell 的恢复范围](../../docs/LIVECELL.md#恢复范围)。

## 共享目录上传的行为

`src/upload/mod.rs` 的 `UploadHandler` 只在接入节点执行，把字节写进共享目录，返回 `UploadTokenKey::sign` 签出的 `shared:<filename>/<MAC>`，MAC 覆盖文件引用与上传者的租户。落盘经 `spawn_blocking` 放到阻塞线程池，NFS 或 EFS 上的慢写不占 async worker。

| 条件 | 浏览器看到的结局 |
| --- | --- |
| 同时落盘的上传已有 16 个 | 带 `Retry-After` 的 `503`，不排队，计入 `kxed_livecell_upload_handler_total{outcome="unavailable"}` |
| 文件超过 5 MiB、page 已有 4 个文件或文件名不合法 | `422` 与这条说明 |
| 写入失败（磁盘满、只读卷） | 固定文案的 `500`，原文只进日志 |
| 目录超过 256 个文件或 256 MiB | 写入前按修改时间删除最早的文件，被删文件的 `shared:` token 随即失效 |

- 不排队的原因：共享卷挂起时阻塞线程既不返回也不能取消，不设上限会占满 tokio 阻塞池。收到 SIGTERM 时 runtime 最多再等 2 s 就放弃这些线程，进程照常退出。
- 文件先写到以 `.` 开头的临时名，`sync_all` 后 rename，再 fsync 目录，其他节点读不到半写的文件；超过 10 分钟的临时文件由任一节点的下一次上传删除。
- page 与 name 只接受 1..=128 字节的 `[A-Za-z0-9._-]` 且不以 `.` 开头，同名上传覆盖旧文件。
- handler 不校验文件类型，客户端声明的 content type 原样返回；业务要接受的类型按文件内容重新判定，见 [Livecell 安全合同](../../docs/LIVECELL.md#9-安全合同)。

## 关键代码

- [src/main.rs](src/main.rs)：进程入口与 `LivecellPlugin` 的构造；上传处理器与 token 密钥取自配置，所以经 `App::plugins_with` 在 start 读完配置后构造。
- [src/access.rs](src/access.rs)：`AuthPlugin` 与匿名放行、JWT issuer 的 override。
- [src/config.rs](src/config.rs)：`livecell_cluster` 段与 `#[config(check = check_cluster)]` 判定，预检与 start 报同一条错误。
- [src/upload/mod.rs](src/upload/mod.rs)：共享目录的 `UploadHandler`、目录预算与按 token 删除的 `on_discard`。
- [src/broadcast.rs](src/broadcast.rs)：三条门禁路由的 token 判定、按 topic 的 `broadcast`、`publish` 与按收件人的 `notify`，句柄的错误已是 `AppErr`，失败一律直接 `?`。
- [src/page.rs](src/page.rs)：`ClusterPage` 的 `mount` 订阅、`noop` 与 `field:note` 事件、`info` 处理公告，以及表单里挂 `verify_token` 的 `avatar` 字段。

## 测试

```bash
cargo test --locked -p kxed-example-livecell-cluster
cargo xtask livecell-cluster-smoke
```

第一条覆盖共享目录上传的大小与条数上限、token 绑定租户、按 token 删除只对同一租户生效、文件名不出共享目录，以及被强制结束的进程留下的临时文件计入预算并被回收。第二条自己构建二进制、建临时共享目录、拉起两个真实进程，自动走完上一节的转发、上传、推送、按收件人的会话通知与它在对端 SIGSTOP、SIGKILL 和重启下的结局、上传途中 SIGKILL owner、SIGKILL 后重挂与 SIGTERM 退出，只在 POSIX 上运行；断言清单与判据见 [Livecell 底座验收](../../docs/LIVECELL.md#12-底座验收)。

## 相关教程

- [Fly 教程的生命周期与部署](../../docs/FLY-GUIDE.md#6-生命周期与部署)
- [Livecell 多进程部署清单](../../deploy/README.md#livecell-多进程)
