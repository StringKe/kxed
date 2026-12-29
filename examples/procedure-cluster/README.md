# 跨节点提交和查询任务

用两个进程共享 SQLite，检查作业状态和用户隔离。准备 OpenSSL 和 jq，在同一终端启动两个后台进程。

组集群见[多实例集群教程](../../docs/guide/16-cluster.md)，调用规则见 [Procedure 手册](../../docs/reference/PROCEDURE.md)。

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

在同一终端启动节点 A。两个节点通过上面显式指定的 SQLite 文件发现对方并共享任务记录。普通内存库和各自的默认本地库无法共享这些记录。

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

等 `8080` 和 `8081` 两个端口的 `/readyz` 都返回 `200`，再创建 `ann` 和 `bob` 的令牌。令牌有效期 10 分钟，过期后用相同的密钥重新签发。由 `ann` 在 A 提交，从 B 查询。

```bash
ann="$(./target/debug/kxed-example-procedure-cluster token issue ann)"
bob="$(./target/debug/kxed-example-procedure-cluster token issue bob)"

ref="$(curl --fail --silent -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{"name":"import"}' http://127.0.0.1:8080/jobs)"
task="$(printf '%s' "$ref" | jq -er .task)"
curl --fail -G -H "authorization: Bearer $ann" --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status; echo
```

等待 `$JOBS_LOG` 中出现 `start import` 和进程号。此时任务在等放行文件，先查状态可以看到它尚未完成。在原终端创建放行文件后再查一次。

```bash
touch "$JOBS_RELEASE"
curl --fail -G -H "authorization: Bearer $ann" --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status; echo
curl --fail -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{}' http://127.0.0.1:8080/rooms/lobby/hit; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -G -H "authorization: Bearer $bob" \
  --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status
```

- `ann` 应看到 `status` 变成 `succeeded`，`output` 是执行进程 PID，与 `$JOBS_LOG` 的 `done import` 行一致。如果仍在运行，只重复状态查询。`bob` 查同一任务应返回 404。
- `rooms.hit` 用房间名选择内存中的 Resident。首次命中 `lobby` 时应返回 1。若要在重启后保留计数，见 [SQL 计数器](../resident-sql/README.md)。
- 放行文件会持续存在，后续任务不会再等待。需要从头演练时，先用 `kill "$node_a" "$node_b"` 停止两个后台进程，再换新的临时目录和共享文件。

[集群测试](tests/cluster/main.rs)会中止正在执行任务的节点，检查租约过期后另一节点能否接管任务。它还会验证 Resident 在失去放置所需的多数节点后返回 `resident_unavailable`。

```bash
cargo test --locked -p kxed-example-procedure-cluster
```

## 源码

[src/main.rs](src/main.rs) · [tests/cluster/node.rs](tests/cluster/node.rs) · [tests/cluster/main.rs](tests/cluster/main.rs)
