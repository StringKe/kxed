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

两个节点就绪后，从 A 获取页面令牌，向 B 发事件。响应应带 `event_id=e1` 和更新后的 `revision`。

```bash
attr() { printf '%s' "$1" | grep -o "$2=\"[^\"]*\"" | head -1 | cut -d'"' -f2; }
HTML="$(curl --fail --silent http://127.0.0.1:18181/)"
PAGE="$(attr "$HTML" data-livecell-page)"
CONNECTION="$(attr "$HTML" data-livecell-connection)"
CSRF="$(attr "$HTML" data-livecell-csrf)"
GUARD="$(attr "$HTML" data-livecell-guard)"
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"$GUARD\",\"revision\":0,\"event_id\":\"e1\",\"kind\":\"event\",\"target\":\"noop\",\"payload\":{},\"updates\":[],\"calls\":[{\"method\":\"noop\",\"params\":[],\"metadata\":{}}]}"; echo
```

停止节点 A，等待 3 秒后在 B 发起 `remount`。检查页面令牌已变化，回显中仍有 `cluster-remount-note`。

```bash
kill "$node_a"
sleep 3
curl --fail --silent -X POST http://127.0.0.1:18182/_livecell -H 'content-type: application/json' \
  -d "{\"version\":1,\"connection\":\"${CONNECTION}\",\"page\":\"${PAGE}\",\"csrf\":\"${CSRF}\",\"guard\":\"$GUARD\",\"revision\":0,\"event_id\":\"r2\",\"kind\":\"remount\",\"target\":\"/\",\"updates\":[{\"path\":\"field:note\",\"value\":\"cluster-remount-note\"}]}"; echo
```

用 `kill "$node_b"` 停止节点 B。运行并发上传和双节点故障恢复测试。

```bash
cargo test --locked -p kxed-example-livecell-cluster
cargo xtask livecell-cluster-smoke
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与权限 | [main.rs](src/main.rs) · [config.rs](src/config.rs) · [access.rs](src/access.rs) |
| 页面交互 | [page.rs](src/page.rs) · [upload/mod.rs](src/upload/mod.rs) · [broadcast.rs](src/broadcast.rs) |
