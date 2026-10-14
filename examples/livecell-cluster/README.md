# Livecell cluster

Livecell 在 `N>1` 下的行为证明：page 状态只在铸造它的进程内存里，浏览器却可以把后续请求打到任意一个进程。这个 example 是 `cargo xtask livecell-cluster-smoke` 的被测应用，同一份代码在 `N=1` 与 `N>1` 下不变，只有配置不同。

页面组件与 [`examples/livecell-foundation`](../livecell-foundation/README.md) 用的是同一套 schema 类型。这里额外做三件事：`mount` 订阅 `cluster:broadcast` topic、`UploadHandler` 写 `livecell_cluster.shared_dir` 指定的共享目录并用 `livecell_cluster.upload_token_secret` 签发上传 token、提供只供门禁使用的 `POST /cluster-broadcast` 与 `POST /cluster-publish` 两条 HTTP 路由。它们每次调用都触发全集群 relay 扇出，所以没有设置 `livecell_cluster.broadcast_token` 时返回 `404`；设置后只接受 `Authorization: Bearer <token>`，其他请求返回 `401`，GET 返回 `405`；push 失败时响应体只有固定文案，错误原文写入日志。部署模板不要设置这个键。

三项都是示例自己的 `livecell_cluster` 配置段（`src/config.rs`），与框架配置一样来自配置目录下的 `[livecell_cluster]` 段、`.env` 或 `KXED__LIVECELL_CLUSTER__SHARED_DIR`、`KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET`、`KXED__LIVECELL_CLUSTER__BROADCAST_TOKEN`，写法见 [配置教程](../../docs/guide/08-config.md)。

共享目录的上传有三层上限：单个文件 5 MiB，每个 page 4 个文件，整个目录 256 个文件、256 MiB。page id 每次挂载都会新发，所以目录总量超出时按修改时间淘汰最早的文件。文件先写到以 `.` 开头的临时名再 rename，其他节点读不到半写的文件。临时文件同样计入目录预算；进程在写入中被强制结束时留下的临时文件，超过 10 分钟后由任一节点的下一次上传删除。

## 门禁

```bash
cargo xtask livecell-cluster-smoke
```

这是这个 example 的主要入口。门禁自己 build 二进制、挑一个临时目录做共享存储、拉起两个真实 OS 进程，等 `kxed_fabric_live_nodes` 在两侧都收敛到 2，然后依次断言：

1. **Pinned 归址转发**。Node A 铸造的 page token 是 48 个十六进制字符，前 16 位是 Node A 的 pinned tag。带这个 token 向 Node B 发一次 `kind:"event"` 的 `POST /_livecell`，Node B 判定自己不是 owner，经 Fabric 向 Node A 发起 `ask_owner`，把 Node A 执行出的 morph 结果回给浏览器。
2. **共享存储上传**。同样带 Node A 的 token 向 Node B 发 `POST /_livecell/upload`。Node B 先向 Node A 申请票据，再在本机调 `UploadHandler` 把字节写进共享目录，最后向 Node A 发起 commit 挂载。文件字节不过 mesh，断言检查共享目录里真的出现了 `<page token>-avatar.png` 且内容一致。
3. **转发指标**。Node B 的 `/metrics` 上 `kxed_livecell_forward_total{op="message",outcome="ok"}`、`op="upload_auth"` 与 `op="upload_commit"` 三条都不小于 1。
4. **push 跨进程扇出**。在 Node B 上建立一条真实 WebSocket 连接并 connect 到 Node B 自己的 page，先确认 Node A 的 `/cluster-broadcast` 对匿名 POST、错误 token 返回 `401`，对 GET 返回 `405`，再带门禁注入的 token 请求 `POST /cluster-broadcast`。Node A 上的 `runtime.push("cluster:broadcast", ...)` 必须经 Fabric relay 到 Node B，并投递到那条连接上。接着在同一条连接上验证 publish：`POST /cluster-publish` 让 Node A 调 `runtime.publish("cluster:announcements", ...)`，只有消息过 mesh，Node B 的 page 在本机执行 `info` 后重渲染，连接收到带 `Announcement: cluster-publish-smoke` 的 morph；匿名 POST 同样是 `401`。
5. **owner SIGKILL 之后的重挂**。给 Node A 发 SIGKILL，不给它任何清理机会。此后带旧 token 向 Node B 发普通 event，Node B 走完 `gone_grace` 后返回 `200` 且体为 `{"kind":"remount",...}`，并回显触发它的 `event_id`；浏览器据此让在途命令失败。接着带同一个旧 token 与表单快照发 `kind:"remount"`，必须拿回真正的 morph、一个新的 48 hex token，以及快照里 `field:note` 的原值。同一个 `(page, event_id)` 再发一次返回同一个 token，不新铸 page。
6. **新 mount 归属存活节点**。SIGKILL 之后重新 `GET /`，新 token 仍是 48 hex，且前 16 位与 Node B 的 tag 相同。
7. **优雅退出**。Node B 收到 SIGTERM 后在进程级 shutdown 预算内以成功状态退出，端口全部释放。

门禁只在 POSIX 上运行，非 Unix 平台直接报错退出，因为断言依赖真实信号语义。

WebSocket 跨节点代理（浏览器把 WebSocket 连到非 owner 节点、由该节点在 mesh 上双向代理帧）不在本门禁里：第 4 条建立的连接落在它自己的 owner 节点上，证明的是 push 扇出而不是连接代理。双向代理由哪个门禁验证、还缺哪一项断言，见 [Livecell 底座验收](../../docs/LIVECELL.md#12-底座验收)。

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

- `KXED__LIVECELL_CLUSTER__SHARED_DIR` 没有默认值，未设置或为空时读 `livecell_cluster` 段即失败：`config check` 预检报 FAIL（退出码见 [配置预检](../../docs/CONFIGURATION.md#配置预检)），正常启动同样失败。N>1 下 `UploadHandler` 必须写全集群可读的位置，相对路径会让每个进程各写自己的 CWD，上传返回成功但另一个进程读不到，这种失败是静默的，因此不给不安全的默认值。真实部署应换成对象存储、共享卷或集中数据库，见下文「对象存储上传」。
- `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` 没有默认值，未设置或短于 32 字节时同样在预检与启动时失败，报错不含密钥内容。上传 token 由浏览器写回字段值，签名绑定文件与租户；各进程密钥不同时，一个进程签发的 token 在另一个进程验不过。
- `KXED__SERVER__HTTP__BIND` 的默认值是 `127.0.0.1:8080`，两个进程跑在同一台机器上必须各自错开，否则第二个进程绑定失败。这个 example 没有注册业务 TCP、UDP 监听，不需要配置它们。
- 两个 `FABRIC` 绑定与 `KXED__FABRIC__SEEDS` 互指，让两个进程发现彼此。
- `KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2` 是硬性要求：`fabric.seeds` 非空时必须声明集群规模，放置 quorum 取 `expected_nodes / 2 + 1`，这里是 2；缺它时启动失败，因为 quorum 为 1 时被隔离的进程会继续自认 owner。

浏览器打开 `http://127.0.0.1:18181/` 或 `http://127.0.0.1:18182/` 都能得到一个可用页面，各自由打开它的那个进程持有。

## 对象存储上传

`object-store` feature（选入 facade 的 `livecell-object-store`）注册 `ObjectStorePlugin` 并把上传换成 `LivecellPlugin::object_store_uploads()`：文件写进 S3 兼容存储，不再读 `livecell_cluster.shared_dir`。桶与凭据取自 `object_store.s3.*`，缺 bucket 时启动失败，键见 [配置参考](../../docs/CONFIGURATION.md)：

```bash
cargo build --locked -p kxed-example-livecell-cluster --features object-store
KXED__OBJECT_STORE__S3__BUCKET=kxed-test \
KXED__OBJECT_STORE__S3__ENDPOINT=http://127.0.0.1:25900 \
KXED__OBJECT_STORE__S3__ALLOW_HTTP=true \
KXED__OBJECT_STORE__S3__ACCESS_KEY_ID=kxed-test \
KXED__OBJECT_STORE__S3__SECRET_ACCESS_KEY="${KXED_SERVICES_S3_SECRET_KEY:?set KXED_SERVICES_S3_SECRET_KEY}" \
KXED__LIVECELL__UPLOADS__TOKEN_KEY_BASE64="${KXED_EXAMPLE_UPLOAD_KEY:?set KXED_EXAMPLE_UPLOAD_KEY to one base64 secret of at least 32 bytes}" \
KXED__SERVER__HTTP__BIND=127.0.0.1:18181 \
  target/debug/kxed-example-livecell-cluster
```

上面的地址是仓库根 `compose.yaml` 里 `storage` profile 的 rustfs，启动方式见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)。多进程时每个进程写同一个桶与 prefix，并使用同一个 `KXED_EXAMPLE_UPLOAD_KEY`：用 `openssl rand -base64 32` 生成一次后共用，否则一个进程签发的上传 token 在另一个进程验不过。Fabric 变量同上一节。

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
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"revision\":0,\"event_id\":\"e1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"
```

`$PAGE` 是 48 个十六进制字符。POST 打在 Node B 上却拿回了 Node A 渲染的结果，这就是 Pinned 归址转发。放置面刚起来时可能返回 `503`，重试即可。

再把同一份凭据用在上传上，`x-kxed-revision` 取该 page 的当前 revision，上一次事件已经把它推到 1：

```bash
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell/upload \
  -H 'content-type: application/octet-stream' \
  -H "x-kxed-page: ${PAGE}" \
  -H "x-kxed-connection: ${CONNECTION}" \
  -H "x-kxed-csrf: ${CSRF}" \
  -H 'x-kxed-revision: 1' \
  -H 'x-kxed-upload-field: field%3Aavatar' \
  -H 'x-kxed-upload-name: avatar.png' \
  -H 'x-kxed-upload-type: image%2Fpng' \
  --data-binary 'cluster-upload-payload'
ls -l /tmp/kxed-livecell-shared
curl --fail --silent http://127.0.0.1:18182/metrics | grep '^kxed_livecell_forward_total'
```

共享目录里应出现 `<page token>-avatar.png`，转发指标三条 `outcome="ok"` 都不为 0。

最后杀掉 Node A 观察重挂。用 SIGKILL，不要用 Ctrl-C：优雅退出走的是另一条路径。

```bash
kill -9 <node A pid>
```

等 3 秒以上（默认 `livecell.forward.gone_grace` 是 3s），再用旧凭据发一次事件：

```bash
curl --silent -X POST http://127.0.0.1:18182/_livecell \
  -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"revision\":0,\"event_id\":\"r1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"
```

响应是 `{"kind":"remount",...}` 并回显 `"event_id":"r1"`。浏览器 runtime 收到它之后会抓当前 DOM 表单脏值、与服务端同步过的 `data-livecell-store` 快照合并，再发一次 `kind:"remount"`。手动模拟这一步：

```bash
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell \
  -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"revision\":0,\"event_id\":\"r2\",\"kind\":\"remount\",\"target\":\"/\",\"updates\":[{\"path\":\"field:note\",\"value\":\"cluster-remount-note\"}]}"
```

响应体里是真正的 morph，带一个新的 48 hex `page`，并且 `cluster-remount-note` 回到了页面上。再发一次同样的请求会拿到同一个 token，不会铸出第二个 page。

## 关键代码

- `src/main.rs` 的 `main`：进程入口是 `#[kxed::main]` 加 `App::run`，启动前安装默认日志，默认输出 info 以上，`RUST_LOG` 可覆盖，stdout 非阻塞写入，写不及时丢新行，不阻塞 tokio worker。停机完成后 runtime 至多再等 2 s（框架常量 `RUNTIME_SHUTDOWN_GRACE`）就返回。
- `src/main.rs` 的 `livecell`：上传处理器与页面的 token 密钥取自配置，所以 `LivecellPlugin` 经 `App::plugins_with` 在 start 读完配置后构造，`main` 只有 `App::new()..run()` 一条路径，不在 `run()` 之前读配置。预检不执行这个函数，部署硬约束（`docs/LIVECELL.md` 第 8.4 节第 1 条）由 `src/config.rs` 的 `#[config(check = check_cluster)]` 判定：`shared_dir` 为空或 `upload_token_secret` 不足 32 字节时，预检与 start 报同一条错误。开启 `object-store` feature 时改用 `App::uses_config::<ObjectStoreUploadSettings>()`，预检校验 `livecell.uploads` 的取值，`app.key` 与 `token_key_base64` 都没配由 start 判定。代价是预检没有 `LivecellPlugin` 实例，只做类型级判定（`livecell` 段与资产目录）；endpoint、CSP、上传上限与 `server.http.max_body_bytes` 的关系、`livecell.i18n` 与文案目录、转发与恢复限额这些实例级判定留到 start，见 [不在预检范围的项](../../docs/CONFIGURATION.md#不在预检范围的项)。
- `src/broadcast.rs` 的 `install`：`POST /cluster-broadcast` 始终挂上，handler 每次从 `ctx.config::<LivecellClusterConfig>()` 读 token，未设置时回 `404`；设置后先比对 Bearer token，再从 state 取 `LivecellRuntime` 调用 `push`，失败翻成 `500` 与固定文案，让门禁拿到非 200 而不是对端读超时，错误原文只写 `tracing` 日志。
- `src/upload/mod.rs` 的 `UploadHandler`：文件名为 `<page>-<name>`，写入共享目录，返回 `UploadTokenKey::sign` 签出的 `shared:<filename>/<MAC>` 作为 token，MAC 覆盖文件引用与上传者的租户。三段式上传里这一段只在接入节点执行，字节不过 mesh。落盘经 `spawn_blocking` 放到阻塞线程池，NFS/EFS 上的慢写不占 async worker。

  | 条件 | 行为 | 指标或日志 |
  |---|---|---|
  | 同时落盘的上传已有 16 个 | handler 立即返回 `LiveError::unavailable`，不排队等待：浏览器收到带 `Retry-After` 的 `503`，响应体只有固定文案。不排队是因为共享卷挂起时阻塞线程既不返回也不能取消，不设上限会占满 tokio 阻塞池，饿死同池的 Fabric 地址解析 | 计入 `kxed_livecell_upload_handler_total{outcome="unavailable"}`，不计入 `failed` |
  | 文件超限、page 已满或文件名不合法 | `LiveError::invalid`，浏览器收到 `422` 与这条说明 | - |
  | 写入失败（磁盘满、只读卷） | `LiveError::internal`，浏览器收到固定文案的 `500` | 原文只进日志 |
  | 目录写入前超出 256 个文件或 256 MiB | 按本文开头的三层上限回收：按修改时间删除最早的文件，不区分它属于哪个 page，被删文件的 `shared:` token 随即失效 | - |

  - 临时文件写完先 `sync_all` 再 rename，rename 后再 fsync 共享目录，主机崩溃后正式文件名下不会是空文件或半截文件。
  - page 与 name 只接受 1..=128 字节的 `[A-Za-z0-9._-]` 且不以 `.` 开头，客户端给的名字因此不能写出共享目录；单个文件最多 5 MiB，每个 page 最多 4 个文件，同名上传覆盖旧文件。
  - handler 不校验文件类型，客户端声明的 content type 原样返回；业务要接受的类型必须按文件内容重新判定，见 [`docs/LIVECELL.md`](../../docs/LIVECELL.md) 第 9 节。
- `src/page.rs` 的 `ClusterPage::mount`：`context.subscribe("cluster:broadcast")` 是跨进程扇出的接收端，对应第 8.2 节第 4 条。
- `src/page.rs` 的 `ClusterPage::info` 与 `src/broadcast.rs` 的 `publish`：`POST /cluster-publish` 与 `/cluster-broadcast` 共用同一个 token 判定，调用 `LivecellRuntime::publish`；订阅了 `cluster:announcements` 的 page 在持有它的进程上执行 `info`，把公告存进组件后重渲染。
- `src/page.rs` 的 `ClusterPage::event`：`noop` 分支是门禁用来触发一次纯转发往返的最小事件；`field:note` 把值存进组件，重挂断言就是拿它证明表单态跨进程恢复了。
- `src/page.rs` 的 `render_cluster_form`：`note` 是唯一没有 `.live()` 的字段，只在整批提交时传递，其余字段每次输入都走一次往返；`avatar` 字段用 `UploadTokenKey` 挂 `verify_token`，只认本集群为同一租户签发的上传 token，共享目录模式的密钥取自 `livecell_cluster.upload_token_secret`；开启 `object-store` feature 时密钥取自 `livecell.uploads.token_key_base64`，没配时从 `app.key` 派生，与 `ObjectStoreUploads` 签发用的是同一把。

## 能保与不能保

重挂恢复的是表单字段值、DOM 脏值与页面 URL。不恢复的是 Rust 组件的私有内存字段、Alpine 局部前端态、进行中的上传流，以及标了 `.sensitive()` 的字段。完整清单在 `docs/LIVECELL.md` 第 8.3 节。

page 归属与 Resident 归属是两套独立机制，之间没有集成信号。`mount` 不得承载「在线设备登记」「入座」这类要求全局唯一性的副作用，这类语义必须落在 Resident 上。

共享卷挂起时，卡在 `spawn_blocking` 里的写入既不返回也不能取消。收到 SIGTERM 后 `App::run` 照常在 shutdown 预算内收尾，runtime 再最多等 2 s 就放弃这些线程、进程正常退出，不会挂到编排器 SIGKILL。被放弃的写入可能已经留下以 `.` 开头的临时文件，由任一节点在 10 分钟后的下一次上传回收；放弃时已经 rename 成功的文件保留在共享目录，按目录预算淘汰。

## 验证

```bash
cargo check --locked -p kxed-example-livecell-cluster
cargo clippy --locked -p kxed-example-livecell-cluster --all-targets -- -D warnings
cargo xtask code-shape
cargo xtask livecell-cluster-smoke
```
