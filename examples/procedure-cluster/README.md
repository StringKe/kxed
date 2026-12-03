# procedure-cluster

演示将业务 procedure 声明到 `task`（持久异步作业）与 `resident`（有状态常驻房间）两个执行位置并在双进程集群上运行，验证发起人身份传递、worker 崩溃自动接管以及存活节点不足 quorum 时的安全拒服。

## 核心看点

- `#[mutation(name = "jobs.run", post = "/jobs", permission = "jobs.run", task)]` 将作业写入共享存储并返回绑定调用者的签名 `TaskRef<u32>`，执行节点在领单时重验发起人权限，规则见 [SPEC 执行位置](../../docs/SPEC.md#执行位置)。
- `#[query(name = "jobs.status", get = "/jobs/status")]` 委托内置 `kxed::task::task_status` 查询进度，其他用户拿同一串签名引用查询一律返回 `404` 防越权探测。
- `#[mutation(name = "rooms.hit", post = "/rooms/{room}/hit", permission = "jobs.run", resident(Room, key = "room"))]` 自动经 Fabric 路由到持有该房间实例的节点串行累加；集群存活节点跌破 `quorum` 时立即返回 503 `resident_unavailable`。
- `AuthPlugin` 统一校验 HS256 JWT（见 [认证教程](../../docs/guide/07-auth.md)），配套离线命令 `token issue <subject>` 签发本地测试凭据。

```mermaid
flowchart LR
    client["Bearer JWT 客户端"] --> n1["接入节点<br/>POST /jobs · POST /rooms/{room}/hit"]
    n1 --> store["共享 SQLite Task 存储"]
    store --> n2["存活执行节点<br/>崩溃后租约到期接管"]
    n1 --> mesh["Fabric 集群路由<br/>Resident Room"]
```

## 本地运行

先编译二进制，并在所有终端准备相同的 `app.key`（签名 `TaskRef` 必需）、JWT 密钥与共享 SQLite 路径：

```bash
cargo build --locked -p kxed-example-procedure-cluster
mkdir -p /tmp/kxed-proc-cluster
export KXED__APP__KEY="$(openssl rand 64 | base64 | tr -d '\n')"
export KXED__AUTH__JWT__SECRET="$(printf 'procedure-cluster-local-key-0032' | base64)"
export KXED__TASKS__STORAGE__URL='sqlite:///tmp/kxed-proc-cluster/tasks.sqlite?mode=rwc'
export JOBS_LOG=/tmp/kxed-proc-cluster/jobs.log
export JOBS_RELEASE=/tmp/kxed-proc-cluster/release
rm -f "$JOBS_LOG" "$JOBS_RELEASE"
```

在终端一启动节点 A（HTTP `8080`，经共享 SQLite 控制表自动发现对端）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__DISCOVERY__MODE=storage \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-procedure-cluster
```

在终端二导出同一组共享环境变量并启动节点 B（HTTP `8081`）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__DISCOVERY__MODE=storage \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-procedure-cluster
```

## 验证请求

在终端三导出相同的 `KXED__AUTH__JWT__SECRET`，为用户 `ann` 与 `bob` 签发凭据，向节点 A 投递作业与房间点击，再从节点 B 跨进程查询结果与越权隔离：

```bash
ann="$(./target/debug/kxed-example-procedure-cluster token issue ann)"
bob="$(./target/debug/kxed-example-procedure-cluster token issue bob)"

ref="$(curl --fail --silent -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{"name":"import"}' http://127.0.0.1:8080/jobs)"
touch /tmp/kxed-proc-cluster/release
task="$(printf '%s' "$ref" | jq -r .task)"
curl --fail -G -H "authorization: Bearer $ann" --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status; echo
curl --fail -X POST -H "authorization: Bearer $ann" -H 'content-type: application/json' \
  -d '{}' http://127.0.0.1:8080/rooms/lobby/hit; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -G -H "authorization: Bearer $bob" \
  --data-urlencode "task=$task" http://127.0.0.1:8081/jobs/status
```

预期 `ann` 在节点 B 查到 `status` 为 `succeeded` 且 `output` 为执行节点 PID，`bob` 查询同一引用返回 `404`。若在 `touch .../release` 前强杀正在执行作业的进程，存活节点会在租约到期后自动接管完成。一键运行多进程故障注入测试：

```bash
cargo test --locked -p kxed-example-procedure-cluster
```

## 一次接管实录

2026-12-03 在本机用同一个可执行文件启动两个进程。任务在 PID `70836` 开始后终止该进程。以下摘录合并了执行日志、进程状态和 HTTP 查询结果，时间为 UTC。

```text
12:41:42.392  start import 70836
12:41:42.401  process 70836 exited (SIGKILL)
12:41:43.923  start import 70842
12:41:44.008  done import 70842
12:41:44.008  HTTP 200 {"status":"succeeded","output":70842}
```

任务由 PID `70842` 完成，日志中只有一条 `done`。重新运行时进程号与时间会变化。

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 装配 `AuthPlugin`、`token issue` 命令、`jobs.run`（`task` 位置）、`jobs.status` 与 `rooms.hit`（`resident` 位置） |
| [tests/cluster/node.rs](tests/cluster/node.rs) | 多进程测试脚手架：动态分配端口、配置短租约并拉起真实节点进程 |
| [tests/cluster/main.rs](tests/cluster/main.rs) | 验证 worker 被 `SIGKILL` 后接管不重做、非本人查询 404 及失联低于 quorum 返回 503 |
