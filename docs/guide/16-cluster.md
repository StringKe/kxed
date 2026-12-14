# 多实例集群

启动两个进程，从不同端口访问同一房间。停掉一个进程，再检查剩余实例如何处理写请求。

## 创建房间服务

新建 `Cargo.toml`。

```toml
[package]
name = "guide-cluster"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/main.rs`。`handled_by` 表示入口进程，`owner_pid` 表示处理房间消息的进程。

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

新建 `config/fabric.toml`，用本机组播发现节点。

```toml
[discovery]
mode = "multicast"

[placement]
expected_nodes = 2
```

## 验证

分别在两个终端启动实例。

启动实例 A（默认 HTTP `127.0.0.1:8080`）：

```bash run
cargo run
```

启动实例 B（HTTP `127.0.0.1:8081`）：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 cargo run
```

等两个实例就绪，至少等待 7.5 秒。在第三个终端执行以下命令。入口 PID 应不同，房间 PID 应相同，计数应连续。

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

预期输出如下。

```text output
ready
ready
different_entry=true
same_owner=true
hits=1,2
```

在实例 B 的终端按 `Ctrl-C`。再执行以下命令，等待成员状态更新后请求实例 A。

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/rooms/lobby/hit
```

预期输出如下。

```text output
503
```

两个节点只剩一个时无法形成多数派。返回 `503` 表示实例 A 拒绝继续写入。重启 B 并等两个实例就绪，再验证写入。

## 选择组网方式

本机联调用 `multicast`，云内网可用共享存储发现 `storage`，固定节点或 Kubernetes 可用 `seeds`。上线前核对[共享状态与集群配置](../how-to/SCALING.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 刚启动前几秒 `/readyz` 返回 `503` `resident takeover pending` | 多实例冷启动或视图变更后的默认 7.5 秒接管保护期 | 等待保护期结束，`/readyz` 会自动变为 `200` |
| 监听 `0.0.0.0` 时启动失败 | 跨机监听缺少 `fabric.psk`、`advertise_cidr`、`server.management.bind` 或 `SecurityPlugin` | 按[集群部署说明](../how-to/SCALING.md)检查密钥、网卡和管理端口 |
| 启动拦截提示某组件仍用本地内存后端 | 启用组网后 Session、Cache、限流、Task 或状态机未切到共享后端 | 开启 `cluster-backends` 切至共享 Redis / SQL，或将确需单机独立的项加入 `fabric.allow_process_local` |
| 2 实例停掉 1 个后房间调用返回 `503` | 2 实例的多数派为 2，单机存活无法排除网络分区脑裂 | 生产环境至少部署 3 实例（`expected_nodes = 3`）以容忍单实例下线 |

继续阅读 [扩容指南](../how-to/SCALING.md)、[`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)、[部署指南](../../deploy/README.md)。
