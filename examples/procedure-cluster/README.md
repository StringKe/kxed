# 跨节点提交和查询任务

用两个进程共享 SQLite，检查作业状态和用户隔离。准备 OpenSSL 和 jq，在同一终端启动两个后台进程。

## 启动

在仓库根目录编译。只生成一次密钥，所有进程都要继承这组环境变量。

```bash
cargo build --locked -p kxed-example-procedure-cluster
workdir=$(mktemp -d)
export KXED__APP__KEY="$(openssl rand 64 | base64 | tr -d '\n')"
export KXED__AUTH__JWT__SECRET="$(openssl rand 32 | base64)"
export KXED__TASKS__STORAGE__URL="sqlite://$workdir/tasks.sqlite?mode=rwc"
export JOBS_LOG=$workdir/jobs.log
export JOBS_RELEASE=$workdir/release
```

在同一终端启动节点 A。两个节点通过 SQLite 发现对方。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__DISCOVERY__MODE=storage \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-procedure-cluster &
node_a=$!
```

启动节点 B，监听 8081。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__DISCOVERY__MODE=storage \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-procedure-cluster &
node_b=$!
```

## 验证

两个节点就绪后，创建 `ann` 和 `bob` 的令牌。由 `ann` 在 A 提交，从 B 查询。

```bash
ann="$(./target/debug/kxed-example-procedure-cluster token issue ann)"
bob="$(./target/debug/kxed-example-procedure-cluster token issue bob)"

ref="$(curl --fail --silent -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{"name":"import"}' http://127.0.0.1:8080/jobs)"
touch "$JOBS_RELEASE"
task="$(printf '%s' "$ref" | jq -r .task)"
curl --fail -G -H "authorization: Bearer $ann" --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status; echo
curl --fail -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{}' http://127.0.0.1:8080/rooms/lobby/hit; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -G -H "authorization: Bearer $bob" \
  --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status
```

`ann` 应看到 `succeeded` 与执行进程 PID。如果仍在运行，稍后重查。`bob` 查询同一任务应返回 404。结束后运行 `kill "$node_a" "$node_b"`。下列测试会中止执行任务的节点，验证租约过期后另一节点接管。

```bash
cargo test --locked -p kxed-example-procedure-cluster
```

## 源码

[src/main.rs](src/main.rs) · [tests/cluster/node.rs](tests/cluster/node.rs) · [tests/cluster/main.rs](tests/cluster/main.rs)
