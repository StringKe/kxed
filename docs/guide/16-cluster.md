# 多实例集群

从两个端口给同一房间的计数器加 1，确认两个进程把消息交给同一个房间实例。再停掉其中一个进程，检查失去多数派时写入是否被拒绝。

## 创建房间服务

新建 `Cargo.toml`。

```toml
[package]
name = "guide-cluster"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/main.rs`。`handled_by` 记录接收 HTTP 请求的进程，`owner_pid` 记录处理房间消息的进程。两个 PID 都在同一台机器上读取，所以能直接比较。`hits` 只保存在房间内存中，重新激活时会从 0 开始。

```rust
use kxed::prelude::*;

#[derive(Default)]
struct Room {
    hits: u64,
}

#[derive(Deserialize, Serialize)]
struct Hit;

#[derive(Deserialize, Serialize)]
struct RoomHit {
    hits: u64,
    owner_pid: u32,
}

#[resident(name = "cluster.room")]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Self::default())
    }
}

#[handles]
impl Handles<Hit> for Room {
    type Reply = RoomHit;

    async fn handle(&mut self, _: Hit, _ctx: &ResidentCtx) -> Result<RoomHit, AppErr> {
        self.hits += 1;
        Ok(RoomHit { hits: self.hits, owner_pid: std::process::id() })
    }
}

#[derive(Serialize)]
struct HitResponse {
    handled_by: u32,
    owner_pid: u32,
    hits: u64,
}

async fn hit_room(ctx: AppCtx, Path(room): Path<String>) -> Result<Json<HitResponse>, AppErr> {
    let reply = ctx.resident::<Room>(room).call(Hit).await?;
    Ok(Json(HitResponse {
        handled_by: std::process::id(),
        owner_pid: reply.owner_pid,
        hits: reply.hits,
    }))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/rooms/{room}/hit", post(hit_room));
        })
        .run()
        .await
}
```

新建 `config/fabric.toml`。两个进程共用这份配置，通过组播互相发现。`expected_nodes = 2` 用于计算多数派，需要自行启动两个进程。这个规模便于观察拒绝写入的行为，不能容忍一个实例下线。

```toml
[discovery]
mode = "multicast"

[placement]
expected_nodes = 2
```

## 验证

在同一工程目录开两个终端。确认 8080 和 8081 端口空闲，避免请求打到其他教程的服务。

启动实例 A（默认 HTTP `127.0.0.1:8080`）：

```bash run
cargo run
```

启动实例 B（HTTP `127.0.0.1:8081`）：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 cargo run
```

两个实例启动后留出至少 7.5 秒，等待发现节点和接管保护期结束。在第三个终端执行以下命令。若 `/readyz` 尚未返回 `ready`，先单独检查两个端口的就绪响应，等它们都就绪再比较计数。

```bash exec
curl --fail --silent http://127.0.0.1:8080/readyz; echo
curl --fail --silent http://127.0.0.1:8081/readyz; echo
A=$(curl --fail --silent -X POST http://127.0.0.1:8080/rooms/lobby/hit)
B=$(curl --fail --silent -X POST http://127.0.0.1:8081/rooms/lobby/hit)
HA=$(printf '%s' "$A" | sed -n 's/.*"handled_by":\([0-9]*\).*/\1/p')
HB=$(printf '%s' "$B" | sed -n 's/.*"handled_by":\([0-9]*\).*/\1/p')
OA=$(printf '%s' "$A" | sed -n 's/.*"owner_pid":\([0-9]*\).*/\1/p')
OB=$(printf '%s' "$B" | sed -n 's/.*"owner_pid":\([0-9]*\).*/\1/p')
HITS_A=$(printf '%s' "$A" | sed -n 's/.*"hits":\([0-9]*\).*/\1/p')
HITS_B=$(printf '%s' "$B" | sed -n 's/.*"hits":\([0-9]*\).*/\1/p')
test "$HA" != "$HB" && echo "different_entry=true"
test "$OA" = "$OB" && echo "same_owner=true"
echo "hits=$HITS_A,$HITS_B"
```

首次访问 `lobby` 应得到以下结果。

```text output
ready
ready
different_entry=true
same_owner=true
hits=1,2
```

`different_entry=true` 说明两个 HTTP 入口确实来自不同进程。`same_owner=true` 和 `hits=1,2` 合起来说明同一房间连续处理了两条消息。重复验证时用新的房间名，或检查两次计数是否相差 1。若结果不符，在第三个终端查看变量 `A` 和 `B` 的原始响应，确认请求成功后再比较三个字段。

在实例 B 的终端按 `Ctrl-C`。再执行以下命令，等待成员状态更新后请求实例 A。

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/rooms/lobby/hit
```

即使原先持有房间的正是 A，这次请求也应得到以下状态码。

```text output
503
```

多数派指超过预期实例数一半的节点。两个节点只剩一个时无法形成多数派。此时 A 仍能接收 HTTP 请求，但会拒绝处理房间消息。去掉 `--output /dev/null` 查看响应体，核对 `resident_unavailable`，再查 A 的 `/readyz` 是否提示 `placement degraded`。

按原命令重启 B。等两个端口重新就绪，再从 A 和 B 各写一次，确认它们重新使用同一持有进程，且计数连续。若房间重新激活，第一次计数可能重回 1。需要接管后保留历史数据时，参照[房间状态保存](14-residents.md#让新实例接手房间)。

## 拆分接入和执行

本篇两个进程都接收 HTTP 并参与房间放置。要让接入进程只处理请求，先准备共享存储和有执行资格的实例，再按[进程角色](../reference/CONFIGURATION.md#进程角色与监听)拆分。两个端口都能响应探针，仍需验证从接入侧提交的工作能在执行侧完成。

## 选择组网方式

组播依赖网络能传递发现消息。若两个本机实例长时间都报告 `placement degraded`，先核对它们实际加载的发现方式和预期实例数。网络不支持组播时，已有共享存储的部署可用 `storage`，有固定节点地址的部署可用 `seeds`。

跨机器时 PID 可能相同，应用要同时记录节点标识。上线前检查[共享状态与集群配置](../how-to/SCALING.md)，按实际部署规模设置 `fabric.placement.expected_nodes`。若需容忍一个实例下线，部署三个参与放置的实例，并把预期数量设为 3。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 刚启动前几秒 `/readyz` 返回 `503` `resident takeover pending` | 多实例冷启动或视图变更后的默认 7.5 秒接管保护期 | 等待保护期结束，`/readyz` 会自动变为 `200` |
| 监听 `0.0.0.0` 时启动失败 | 跨机监听缺少 `fabric.psk`、`advertise_cidr`、`server.management.bind` 或 `SecurityPlugin` | 按[集群部署说明](../how-to/SCALING.md)检查密钥、网卡和管理端口 |
| 启动拦截提示某组件仍用本地内存后端 | 启用组网后 Session、Cache、限流、Task 或状态机未切到共享后端 | 开启 `cluster-backends` 只编入 Redis 驱动，还要把对应插件的 `backend` 设为 `redis`，或改用共享 SQL 后端。Task 存储也要指向共享库。确实要各实例独立的项加入 `fabric.allow_process_local` |
| 2 实例停掉 1 个后房间调用返回 `503` | 2 实例的多数派为 2，单机存活无法排除网络分区脑裂 | 生产环境至少部署 3 实例（`expected_nodes = 3`）以容忍单实例下线 |

继续阅读 [扩容指南](../how-to/SCALING.md)、[`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)、[部署指南](../../deploy/README.md)、[跨节点任务示例](../../examples/procedure-cluster/README.md)、[房间计数器示例](../../examples/resident-sql/README.md)。
