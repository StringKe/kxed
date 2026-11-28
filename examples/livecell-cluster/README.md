# livecell-cluster

演示在无粘性负载均衡的多进程集群中运行有状态 Livecell 页面：任意节点接入的事件自动经 Fabric 透明转发至页面 owner 节点，集群广播跨节点实时扇出，owner 崩溃后浏览器无感重挂恢复表单脏值。

## 核心看点

- **Pinned 归址透明代理**：48 位十六进制 page token 前 16 位编码 owner 节点标签，非 owner 节点收到请求后经 Fabric 转发给 owner 执行，见 [状态位置与 Pinned 归址](../../plugins/livecell/engine/docs/LIVECELL.md#81-状态位置与-pinned-归址)。
- **跨进程广播与定向通知**：`broadcast`、`publish` 与按用户 `Uid` 投递的 `notify` 自动扇出到各节点上的活跃页面连接，见 [跨节点透明代理与集群扇出](../../plugins/livecell/engine/docs/LIVECELL.md#82-跨节点透明代理与集群扇出)。
- **文件字节旁路集群 mesh**：默认通过跨进程文件锁写入共享目录并签发绑定租户 MAC 的上传凭据；开启 `object-store` feature 时直传 S3 兼容存储，核对项见 [Livecell 多进程部署清单](../../deploy/README.md#livecell-多进程)。
- **Owner 崩溃无感重挂**：owner 进程被 `SIGKILL` 后，存活节点下发 `kind: "remount"` 引导客户端携带未提交表单脏值与 store 快照原地重建，见 [状态恢复](../../plugins/livecell/engine/docs/LIVECELL.md#83-状态恢复)。

```mermaid
flowchart LR
    browser["浏览器客户端<br/>48-hex Pinned Page Token"] --> nodeB["Node B :18182<br/>非 Owner 接入节点"]
    nodeB -->|"Fabric Pinned 转发"| nodeA["Node A :18181<br/>Page Owner"]
    nodeB -->|"写共享卷 / S3"| store["共享上传目录或对象存储"]
    nodeA -.->|"SIGKILL 后由 Node B 触发 remount"| nodeB
```

## 本地运行

先编译二进制并创建双节点共用的上传目录与 32 字节以上签名密钥：

```bash
cargo build --locked -p kxed-example-livecell-cluster
mkdir -p /tmp/kxed-livecell-shared
export KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET="$(openssl rand -hex 32)"
```

在终端一启动 Node A（HTTP `18181`，经本机加密组播自动发现）：

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18181 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster
```

在终端二导出同一个 `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` 并启动 Node B（HTTP `18182`）：

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18182 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster
```

| 配置键 | 环境变量 | 说明 |
| --- | --- | --- |
| `livecell_cluster.shared_dir` | `KXED__LIVECELL_CLUSTER__SHARED_DIR` | 各节点共用的可读写上传目录（必填，支持跨进程文件锁） |
| `livecell_cluster.upload_token_secret` | `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` | 上传凭据签名密钥（必填，至少 32 字节，全集群一致） |
| `livecell_cluster.broadcast_token` | `KXED__LIVECELL_CLUSTER__BROADCAST_TOKEN` | 冒烟测试路由 `/cluster-*` 访问密钥；未配置时返回 `404` |

## 验证请求

待双节点收敛后，从 Node A 拉取首屏获取 Pinned token，再故意将事件请求发往 Node B 验证跨节点转发：

```bash
attr() { printf '%s' "$1" | grep -o "$2=\"[^\"]*\"" | head -1 | cut -d'"' -f2; }
HTML="$(curl --fail --silent http://127.0.0.1:18181/)"
PAGE="$(attr "$HTML" data-livecell-page)"
CONNECTION="$(attr "$HTML" data-livecell-connection)"
CSRF="$(attr "$HTML" data-livecell-csrf)"
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"user\",\"revision\":0,\"event_id\":\"e1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"; echo
```

接着用 `kill -9` 终止 Node A，等待 3 秒（`livecell.forward.gone_grace`）后再向 Node B 发送 `remount` 请求携带脏字段值，即可在 Node B 重建页面状态并拿到新 token：

```bash
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"user\",\"revision\":0,\"event_id\":\"r2\",\"kind\":\"remount\",\"target\":\"/\",\"updates\":[{\"path\":\"field:note\",\"value\":\"cluster-remount-note\"}]}"; echo
```

一键运行上传并发单测与双节点全链路故障冒烟门禁：

```bash
cargo test --locked -p kxed-example-livecell-cluster
cargo xtask livecell-cluster-smoke
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 进程入口，加载预检配置并装配 `LivecellPlugin` 与上传处理器 |
| [src/config.rs](src/config.rs) | `livecell_cluster` 配置结构与启动期一致性校验 |
| [src/access.rs](src/access.rs) | `AuthPlugin` 挂载：默认放行匿名访问，携带 JWT 时识别登录身份 |
| [src/page.rs](src/page.rs) | `ClusterPage` 组件：订阅 `cluster:broadcast`、响应表单编辑与核验上传凭据 |
| [src/upload/mod.rs](src/upload/mod.rs) | 基于 `.upload.lock` 跨进程锁、原子重命名与容量淘汰（256 文件 / 256 MiB）的 `UploadHandler` |
| [src/broadcast.rs](src/broadcast.rs) | 触发集群级 `broadcast`、`publish` 与按用户 `notify` 的受保护测试路由 |
