# 让 Livecell 页面跨节点恢复

准备 OpenSSL，在同一终端执行全部命令。在 A 打开页面，从 B 提交事件，关闭 A 后在 B 恢复输入。

## 启动

在仓库根目录编译，创建共享上传目录。两个节点必须使用同一把密钥，只生成一次。

```bash
cargo build --locked -p kxed-example-livecell-cluster
mkdir -p /tmp/kxed-livecell-shared
export KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET="$(openssl rand -hex 32)"
```

在后台启动 A，监听 18181。

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18181 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster &
node_a=$!
```

在同一终端启动 B，监听 18182。

```bash
KXED__LIVECELL_CLUSTER__SHARED_DIR=/tmp/kxed-livecell-shared \
KXED__SERVER__HTTP__BIND=127.0.0.1:18182 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  target/debug/kxed-example-livecell-cluster &
node_b=$!
```

| 配置键 | 环境变量 | 说明 |
| --- | --- | --- |
| `livecell_cluster.shared_dir` | `KXED__LIVECELL_CLUSTER__SHARED_DIR` | 各节点共用的可读写上传目录（必填，支持跨进程文件锁） |
| `livecell_cluster.upload_token_secret` | `KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET` | 上传凭据签名密钥（必填，至少 32 字节，全集群一致） |
| `livecell_cluster.broadcast_token` | `KXED__LIVECELL_CLUSTER__BROADCAST_TOKEN` | 冒烟测试路由 `/cluster-*` 访问密钥。未配置时返回 `404` |

## 验证

### 验证跨节点转发

两个节点发现彼此后，从 A 获取页面令牌，向 B 发事件。响应要返回本次的 `event_id=e1`，`revision` 从 0 增至 1，没有命令错误，也没有要求重挂的 `remount` 效果。仅凭 HTTP 200 无法判断转发成功。

```bash
livecell_cluster_attr() { printf '%s' "$1" | grep -o "$2=\"[^\"]*\"" | head -1 | cut -d'"' -f2; }
HTML="$(curl --fail --silent http://127.0.0.1:18181/)"
PAGE="$(livecell_cluster_attr "$HTML" data-livecell-page)"
CONNECTION="$(livecell_cluster_attr "$HTML" data-livecell-connection)"
CSRF="$(livecell_cluster_attr "$HTML" data-livecell-csrf)"
GUARD="$(livecell_cluster_attr "$HTML" data-livecell-guard)"
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"$GUARD\",\"revision\":0,\"event_id\":\"e1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"; echo
```

### 验证失去原节点后的重挂

停止 A，先等 3 秒让集群更新节点状态。向 B 发送 `remount`，携带浏览器仍保留的 `field:note`。这次请求主动重放可恢复输入，不能据此推断原进程中的对象仍然存在。

```bash
kill "$node_a"
sleep 3
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"$GUARD\",\"revision\":0,\"event_id\":\"r2\",\"kind\":\"remount\",\"target\":\"/\",\"updates\":[{\"path\":\"field:note\",\"value\":\"cluster-remount-note\"}]}"; echo
```

核对返回的 `event_id` 是 `r2`，页面令牌不同于 `$PAGE`，并且 `morph` 内容里有 `cluster-remount-note`。只有再次要求 `remount` 的响应说明尚未恢复。节点发现慢时，先核对组播、预期节点数和两端是否共用目录与密钥。上传文件也要验证两端都能访问。

用 `kill "$node_b"` 停止节点 B。以下冒烟测试还会先向已失效的页面发送普通事件，验证回执保留触发事件 ID，再提交快照并检查新页面。详见[重挂断言](../../tools/xtask/src/livecell_cluster_smoke/remount.rs)与[恢复范围](../../crates/livecell/docs/LIVECELL.md#恢复范围)。

```bash
cargo test --locked -p kxed-example-livecell-cluster
cargo xtask livecell-cluster-smoke
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与权限 | [main.rs](src/main.rs) · [config.rs](src/config.rs) · [access.rs](src/access.rs) |
| 页面交互 | [page.rs](src/page.rs) · [upload/mod.rs](src/upload/mod.rs) · [broadcast.rs](src/broadcast.rs) |
