# 应用间通信

[官方插件](README.md)

用 `MeshPlugin`，不同的 `kxed` 应用可以在内网互相调用、双向传流、发送异步通知，并把一次请求同时发给多个副本。应用之间在独立的私网端口上保持 WebSocket 长连接，两端都能发起调用。默认路径 `/_mesh/v1`，WebSocket 子协议 `kxed-mesh-v1`，协议版本 `2`，帧和业务载荷采用 `postcard` 二进制编码。

## 适用边界：Fabric 与 MeshPlugin

| 维度 | Fabric（内置） | MeshPlugin（`mesh` feature） |
| --- | --- | --- |
| 适用范围 | 同一应用的多个实例（同一二进制与 `app.slug`） | 多个不同 `kxed` 应用之间私网互联（各自独立进程与 `app.slug`） |
| 典型场景 | Resident 路由、Task/Event 跨节点分发、Presence 广播 | 跨应用同步 RPC、双向实时流、异步通知、多副本并发扇出 |
| 建链拓扑 | 同应用节点全网状加密 TCP（上限 32 活实例） | 独立私网监听加按需单向拨号（`failover` / `all`），建链后正反向完全对等 |
| 鉴权机制 | `fabric.psk` 与 `fabric.psk_accept` 轮换 | `mesh.psk` 与 `mesh.previous_psks`（`blake3` keyed-MAC）及 `mesh.allow_peers`、`mesh.allow_ips` |
| 业务侵入 | 对业务透明，无需手写调用路由 | 业务显式调用 `ctx.mesh().peer("slug")` 并注册处理器 |

## 三面隔离与私网监听模型

`kxed` 将业务流量、运维探针与跨应用互联分离到三个独立监听面，适用于 VPC 内网、WireGuard、Tailscale 或本机回环等私网直连环境：

| 监听面 | 配置项 | 职责与边界 |
| --- | --- | --- |
| Business 面 | `server.http.bind` | 面向公网或反向代理的业务 HTTP 与浏览器 WebSocket；不挂载 Mesh 端点（`MeshPlugin::routes` 返回空） |
| Management 面 | `server.management.bind` | `/healthz`、`/readyz`、`/metrics` 与 `/stat` 等运维端点 |
| Mesh 私网面 | `mesh.bind` | `MeshPlugin` 独立 TCP 监听器（可选原生 `mesh.tls.enabled`），直连私网，不经过公网反代与 `SecurityPlugin` 中间件 |

独立监听器的接入与宿主联动规则：

1. **L4 源 IP 与连接数闸门**：收到 TCP 连接后，在 TLS 握手与 HTTP 解析之前按内核 `peer_addr`（自动规整 IPv4-mapped IPv6）校验 `mesh.allow_ips` 与 `mesh.max_connections`，不读取 `X-Forwarded-For`、`X-Real-IP` 这类转发头；超限或未命中白名单直接断连并计入 `kxed_mesh_rejects_total`。
2. **精确路径与子协议校验**：入站请求必须在 `mesh.handshake_timeout` 总预算内完成可选 TLS、精确路径 `mesh.path` 与 `Sec-WebSocket-Protocol: kxed-mesh-v1` 升级；路径不匹配回 `404`，普通非 WebSocket HTTP 请求或缺失子协议回 `426 Upgrade Required`。
3. **端口冲突预检**：`mesh.bind` 纳入宿主 `check_config` 与启动前监听去重，禁止与 `server.http.bind`、`server.management.bind` 或其他 TCP 监听器绑定同一地址。
4. **进程角色与 Worker 跳过**：`ProcessRole::Worker` 默认跳过 `mesh.bind`（`ctx.mesh().bound_addr()` 与 `Running::mesh_addr()` 返回 `None`），仅保留出站拨号器以支持后台任务主动调用其他服务；确需在 Worker 接听时显式设置 `mesh.listen_in_worker = true`。
5. **运行期地址发现与告警**：绑定成功后可通过 `Running::mesh_addr()`、`AddrFile.mesh`、`./app about` 的 `mesh` 字段与 `ctx.mesh().bound_addr()` 读回实际地址（支持 `:0` 随机端口）。绑定非回环地址且同时未配置 `mesh.allow_ips` 与 `mesh.tls.enabled` 时，启动日志输出警告。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["mesh"] }
```

在服务端与调用端注册 `MeshPlugin`（同一应用可同时暴露处理器并主动拨号其他服务）：

<!-- 不编译：多应用私网对等互联装配与调用示例 -->
```rust,ignore
use kxed::plugins::mesh::{AppCtxMesh, MeshCaller, MeshPlugin, MeshStream};
use kxed::prelude::*;
use kxed::tracing;

#[derive(Serialize, Deserialize)]
struct PriceReq {
    sku: String,
}

#[derive(Serialize, Deserialize)]
struct PriceResp {
    cents: i64,
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let mesh = MeshPlugin::new()
        .with_call_handler("pricing.quote", |_caller: MeshCaller, req: PriceReq| async move {
            Ok(PriceResp {
                cents: if req.sku == "pro" { 9900 } else { 1900 },
            })
        })
        .with_notify_handler("cache.invalidate", |_caller: MeshCaller, key: String| async move {
            tracing::info!(%key, "invalidate local cache");
            Ok(())
        })
        .with_stream_handler("logs.tail", |_caller: MeshCaller, _filter: String, mut stream: MeshStream| async move {
            while let Some(line) = stream.recv::<String>().await? {
                stream.send(&format!("echo:{line}")).await?;
            }
            stream.close()?;
            Ok(())
        });

    App::new().plugin(mesh).run().await
}
```

在任意持有 `AppCtx` 的 HTTP handler、Procedure、Task 或 Mesh 处理器内，经 `AppCtxMesh` 获取 `MeshClient`：

<!-- 不编译：经 ctx.mesh() 发起 RPC、流、通知、多副本扇出与状态查询示例 -->
```rust,ignore
use kxed::plugins::mesh::AppCtxMesh;
use kxed::prelude::*;
use std::time::Duration;

async fn invoke(ctx: &AppCtx) -> Result<(), AppErr> {
    let mesh = ctx.mesh();
    let _local_addr = mesh.bound_addr();
    let _online_instances = mesh.instances();
    let billing = mesh.peer("billing");

    // 同步 RPC（可定向实例、覆写超时并附带元数据）
    let quote: PriceResp = billing
        .timeout(Duration::from_secs(3))
        .with_meta("x-tenant", "acme")
        .call("pricing.quote", &PriceReq { sku: "pro".into() })
        .await?;

    // 异步通知（发后即忘 / 带 Ack / 无 Ack 并发扇出 / 带 Ack 并发扇出）
    billing.notify("audit.log", &"created".to_string()).await?;
    billing.notify_ack("cache.invalidate", &"sku:pro".to_string()).await?;
    let _ = billing.broadcast("cache.hint", &"warm".to_string()).await?;
    let report = billing
        .concurrency(16)
        .broadcast_all("cache.invalidate", &"all".to_string())
        .await?;
    let _ = (quote, report.is_all_delivered(), report.skipped_draining);

    // 双向实时流
    let mut stream = billing.open_stream("logs.tail", &"warn".to_string()).await?;
    stream.send(&"hello".to_string()).await?;
    let _reply: Option<String> = stream.recv().await?;
    stream.close()?;
    Ok(())
}
```

## 配置键与默认值（命名空间 `mesh`）

`MeshConfig` 实现 `ConfigSection`（命名空间 `"mesh"`），`config show` 自动对 `mesh.psk` 与 `mesh.previous_psks` 脱敏。装配期可用 `MeshPlugin::new().with_config(cfg)` 显式覆盖配置。启用时 `mesh.bind` 与 `mesh.peers` 不能同时为空。

| 配置键 | 默认值 | 说明 |
| --- | --- | --- |
| `mesh.enabled` | `false` | 是否启用 `MeshPlugin`；为 `false` 时不绑定监听端口也不启动拨号器 |
| `mesh.bind` | `null` | 独立私网 TCP 监听地址（`SocketAddr`，如 `"10.61.5.21:28003"`、`"127.0.0.1:0"`）；省略时仅运行出站拨号 |
| `mesh.listen_in_worker` | `false` | `ProcessRole::Worker` 角色是否启用 `mesh.bind`；默认跳过监听，仅保留出站拨号 |
| `mesh.path` | `"/_mesh/v1"` | WebSocket 精确升级路径（`DEFAULT_MESH_PATH`），须为非根规范路径（以 `/` 开头，不含尾斜杠、`.`/`..` 或 `%XX` 转义） |
| `mesh.psk` | `null` | 预共享密钥（`SecretString`），`enabled = true` 时必填且长度至少 32 字节（`MIN_PSK_BYTES`） |
| `mesh.previous_psks` | `[]` | 历史预共享密钥列表，仅用于握手验签，每项长度至少 32 字节，支持零停机密钥轮转 |
| `mesh.allow_peers` | `[]` | 允许接入的对端 `app.slug` 白名单；为空时允许任意通过 PSK 验签的实例 |
| `mesh.allow_ips` | `[]` | 入站来源 IP / CIDR 白名单（支持 IPv4/IPv6 与 IPv4-mapped IPv6 规整）；在 TCP 接入层按内核 `peer_addr` 判定，不信任转发头 |
| `mesh.require_tls` | `false` | 强制传输层 TLS；为 `true` 时出站拒绝 `ws://`，且配置了 `mesh.bind` 时强制 `mesh.tls.enabled = true` |
| `mesh.tls.enabled` | `false` | 是否在 `mesh.bind` 独立监听器上启用原生服务端 TLS（`rustls`） |
| `mesh.tls.cert_path` | `null` | 服务端 PEM 证书链文件路径；`mesh.tls.enabled = true` 时必填并在 `check_config` 预检读取与配对 |
| `mesh.tls.key_path` | `null` | 服务端 PEM 私钥文件路径；`mesh.tls.enabled = true` 时必填并在 `check_config` 预检配对 |
| `mesh.tls_ca_pem` | `null` | 可选自定义 X.509 根证书 PEM 文本，叠加系统根证书与 `webpki-roots`，用于出站 `wss://` 私有 CA 校验 |
| `mesh.e2e_mode` | `"preferred"` | 应用层端到端 AEAD 加密（ChaCha20-Poly1305）协商策略：`off`、`preferred` 或 `required` |
| `mesh.dial_timeout` | `"5s"` | 出站 DNS 解析、TCP / TLS 建链与 WebSocket 升级超时，必须大于 0 |
| `mesh.handshake_timeout` | `"5s"` | 入站可选 TLS + HTTP/WS 升级与双向 Hello 握手总超时，必须大于 0 |
| `mesh.heartbeat_interval` | `"10s"` | 常规 `Ping` 心跳周期，必须大于 0；连续 `3 * heartbeat_interval` 未收到任何帧判定断连并更新 EWMA RTT |
| `mesh.reconnect_backoff` | `"500ms"` | 出站断线重连初始退避时长，必须大于 0，按 Equal Jitter 指数退避倍增至上限 30 秒 |
| `mesh.default_call_timeout` | `"10s"` | 同步 RPC、通知与扇出广播的默认总超时，必须大于 0 |
| `mesh.dns_refresh_interval` | `"30s"` | `dial_mode = "all"` 下的周期 DNS 对账间隔（`DEFAULT_DNS_REFRESH_INTERVAL_SECS`），必须大于 0 |
| `mesh.max_frame_bytes` | `65536` | 单帧上限（`DEFAULT_MAX_FRAME_BYTES`），允许范围 `1024..=65536`（`MIN_FRAME_BYTES` 至 64 KiB） |
| `mesh.max_in_flight` | `256` | 单连接最大在途请求数（`DEFAULT_MAX_IN_FLIGHT`），超限拒绝新请求并回 `Overloaded` |
| `mesh.max_connections` | `256` | 入站最大并发连接上限（`DEFAULT_MAX_CONNECTIONS`），超限在 TCP 层直接拒绝 |
| `mesh.stream_initial_credits` | `32` | 每条双向流初始信用窗口（`DEFAULT_STREAM_INITIAL_CREDITS`），必须大于 0 |
| `mesh.compression_threshold_bytes` | `1024` | 自适应透明 Deflate 压缩阈值（`DEFAULT_COMPRESSION_THRESHOLD_BYTES`，`0` 关闭）；先压缩后加密，解压受 `max_frame_bytes` 保护防炸弹 |
| `mesh.instance_id` | `null` | 本实例对外通告的标识；省略时自动生成 UUIDv4，显式指定须为 `1..=128` 字节（`MAX_INSTANCE_ID_BYTES`）可见非空白 ASCII（不含 `"`、`'`、`$`） |
| `mesh.peers.<slug>.urls` | `[]` | 对端服务的 WebSocket URL 列表，每项须以 `ws://` 或 `wss://` 开头 |
| `mesh.peers.<slug>.connections` | `1` | 对端每个目标端点维持的并发连接数（`DEFAULT_PEER_CONNECTIONS`，范围 `1..=16`，即 `MAX_PEER_CONNECTIONS`） |
| `mesh.peers.<slug>.dial_mode` | `"failover"` | 拨号拓扑模式：`failover`（单轮快切故障转移）或 `all`（静态 IP 与 DNS 全记录各自建链并周期对账，单 peer 总连接上限 `64` 即 `MAX_PEER_TOTAL_CONNECTIONS`） |
| `mesh.peers.<slug>.e2e_mode` | `null` | 按对端覆盖的 E2E 加密策略（`off` / `preferred` / `required`）；省略时继承 `mesh.e2e_mode` |

下面展示 VPC / WireGuard / Tailscale 私网直连配置：本机服务 `gateway` 在独立私网端口监听并仅放行内网网段，同时以 `dial_mode = "all"` 直连 `billing` 的全部副本（共享密钥通过环境变量 `KXED__MESH__PSK` 注入）。

```toml
# config/app.toml
slug = "gateway"
```

```toml
# config/mesh.toml
enabled = true
bind = "10.61.5.10:28003"
listen_in_worker = false
path = "/_mesh/v1"
previous_psks = []
allow_peers = ["billing", "inventory"]
allow_ips = ["10.61.0.0/16", "100.64.0.0/10"]
e2e_mode = "preferred"
dns_refresh_interval = "30s"

[peers.billing]
urls = ["ws://billing.internal:28003/_mesh/v1"]
connections = 2
dial_mode = "all"
```

## 协议 v2 握手、能力协商与分桶防重放

WebSocket 升级完成后，双方在 `mesh.handshake_timeout` 窗口内交换协议 v2 `HelloFrame`（`MESH_PROTOCOL_VERSION = 2`，MAC 密钥派生上下文 `"kxed-mesh-v2-hello-mac"`），字段包含：

- **身份与代次**：`protocol_version`、`app_slug`、`instance_id`、`boot_id`（进程启动生成的 16 字节随机标识）、`dial_slot`（出站拨号泳道号 `Option<u32>`，入站为 `None`）、`conn_epoch`（同一泳道单调递增的连接代次）。
- **能力与鉴权**：`capabilities`（`CAP_E2E_SUPPORTED = 1 << 0`、`CAP_E2E_REQUIRED = 1 << 1`、`CAP_WORKERS_DIAL = 1 << 2`）、`timestamp_ms`、16 字节随机 `nonce` 与 32 字节 `blake3` keyed-MAC。`CAP_WORKERS_DIAL` 只用于互拨判定，不参与 E2E 协商：`web` 角色、未开启 `mesh.listen_in_worker` 且配置了 `peers` 的进程会在 Hello 中带上它。

握手校验依次执行：

1. 核对 `protocol_version == 2` 且 `app_slug`、`instance_id` 非空，否则回 `HelloRejectCode::ProtocolMismatch` 或 `AuthFailed`。
2. 核对 `timestamp_ms` 与本机时钟偏差不超过 60 秒；随后按 `app_slug` 分桶的有界防重放窗口校验 `(app_slug, nonce)`（125 秒 TTL 覆盖 `±60s` 偏差窗、单 peer 上限 2,048 条、全局上限 16,384 条，同 peer 桶内 FIFO 淘汰，全局满时对新 peer fail-closed，绝不驱逐其他 peer 未过期条目），重放回 `HelloRejectCode::ReplayedNonce`。
3. 用 `mesh.psk` 与 `mesh.previous_psks` 依次常量时间验签，失败回 `HelloRejectCode::AuthFailed`。
4. 核对本地非空 `mesh.allow_peers`（未命中回 `HelloRejectCode::PeerNotAllowed`）；出站连接额外校验对端 `app_slug` 与本地 `peers.<slug>` 严格一致。
5. 按下表协商 ChaCha20-Poly1305 E2E 会话加密（使用匹配 PSK 与双方 `nonce` 派生双向独立密钥及严格递增 64 位 counter，启用后明文帧 fail-closed 断连）；协商失败回 `HelloRejectCode::CapabilityMismatch`。

| 本地 `e2e_mode` \ 对端策略 | `off` | `preferred` | `required` |
| --- | --- | --- | --- |
| `off` | 明文 | 明文 | 拒绝（`CapabilityMismatch`） |
| `preferred` | 明文 | E2E 加密 | E2E 加密 |
| `required` | 拒绝（`CapabilityMismatch`） | E2E 加密 | E2E 加密 |

结构化拒绝码 `HelloRejectCode` 涵盖 8 类原因：`AuthFailed`、`PeerNotAllowed`、`ReplayedNonce`、`ProtocolMismatch`、`CapabilityMismatch`、`InstanceIdConflict`、`StaleEpoch`、`DuplicateDirection`。其中后三类在握手加密通道建立后的会话注册仲裁阶段发出。

### PSK 无停机三步轮转

每端用当前 `mesh.psk` 签名，用 `mesh.psk` 加 `mesh.previous_psks` 验签。轮转须分三步：

1. 保持旧主密钥不变，先把新密钥加入所有对端的 `mesh.previous_psks` 并生效。
2. 逐个实例将 `mesh.psk` 切为新密钥、旧密钥留在 `mesh.previous_psks`，验证新建立的双向连接握手正常。
3. 确认全部实例均已切换并完成重连后，再从 `mesh.previous_psks` 移除旧密钥。已有长连接不触发新握手，不可仅凭在线连接数判定轮换完成。

见[握手实现](../src/mesh/session/handshake.rs)与[安全互通测试](../src/mesh/tests/wan.rs)。

## 多副本生命周期与四大边界行为

握手完成后，注册表按 `(peer_slug, instance_id, boot_id, dial_slot, conn_epoch, direction)` 执行原子仲裁，处理以下四类边界场景：

| 场景 | 判定条件 | 行为与结果 |
| --- | --- | --- |
| 多连接并存与断线重连 | 同 `(peer_slug, instance_id, boot_id)` | 不同 `dial_slot` 并存（如 `connections = 4`），对外聚合为 1 个实例；同 `dial_slot` 闪断重连且 `conn_epoch` 更高时立即原子淘汰未在排水的旧会话（计 `kxed_mesh_sessions_evict_total{reason="slot_reconnect"}`），不强制断开已标记 `draining` 的会话；`conn_epoch` 不高于现存连接时拒绝并回 `HelloRejectCode::StaleEpoch` |
| 固定 `instance_id` 进程重启 `<= 1.5s` 探活接管 | 同 `(peer_slug, instance_id)`、新 `boot_id`，旧会话失活 | 注册表返回 `NeedProbe`；锁外向旧会话代表连接发送高位标记（`1 << 63`）即时探活 `Ping`，限时 `min(handshake_timeout / 2, 1.5s)`；旧连接关闭或超时未回 `Pong` 即淘汰旧 `boot_id` 全部会话（计 `reason="ghost_incarnation"`）并由新会话接管 |
| 双活误配 `InstanceIdConflict`（First-Live-Wins） | 同 `(peer_slug, instance_id)`、新 `boot_id`，旧会话探活回复 `Pong` | 原实例确认为活体，保留先到连接；后到连接收到 `HelloRejectCode::InstanceIdConflict` 与 `MeshError::InstanceIdConflict`（`mesh_instance_id_conflict`），出站不重置退避并记录 `ERROR` 日志 |
| 双向互拨确定性 Tie-Break | 同 `(peer_slug, instance_id, boot_id)` 同时存在入站与出站非排水连接 | 按 `(app_slug, instance_id, boot_id)` 字典序确定胜出方向：本端键小于对端键保留 `Outbound`，否则保留 `Inbound`；主动淘汰劣势旧连接（`reason="duplicate_direction"`）并对劣势新连接回 `HelloRejectCode::DuplicateDirection`（`MeshError::DuplicateDirection` / `mesh_direction_conflict`）；让步拨号器在本地存在健康入站连接时挂起等待该实例的健康入站会话注销，避免连接风暴与互踢死锁。双方都带 `CAP_WORKERS_DIAL` 时互拨是预期行为，只记 `debug`（`role_capabilities`），不再告警；否则每 peer 每小时记一条 `warn`（`mutual dialing detected`），滚动升级期间旧版对端按这一规则收敛 |

## 五类通信语义、定向路由与在线视图

建链后主动拨号方（`MeshDirection::Outbound`）与被动接听方（`MeshDirection::Inbound`）完全对等，单向建链即可双向发起全部五类调用：

| 类别 | 服务端注册 | 调用端方法 | 关键语义 |
| --- | --- | --- | --- |
| 同步 RPC | `with_call_handler` | `peer.call::<Req, Resp>(method, &req)` | 受 `timeout`（默认 `mesh.default_call_timeout`）与外层 `AppCtx` deadline 截断约束；超时或 Future drop 自动发送 `Cancel` 帧 |
| 双向实时流 | `with_stream_handler` | `peer.open_stream(method, &req)` | 返回 `MeshStream`（可 `split()` 为 `MeshStreamSender` / `MeshStreamReceiver`），初始信用 `mesh.stream_initial_credits`，消费半窗自动补发 `StreamCredit`；未显式 `close()` 即 drop 时自动发 `Cancel` |
| 发后即忘通知 | `with_notify_handler` | `peer.notify(topic, &evt)` | 写入帧队列即返回，不等待对端执行回执 |
| 带确认通知 | `with_notify_handler` | `peer.notify_ack(topic, &evt)` | 等待对端处理器执行完毕并回发 `Ack` 帧；处理器 `AppErr` 以 `MeshError::Remote` 返回 |
| 多副本并发扇出 | `with_notify_handler` | `peer.broadcast` / `peer.broadcast_all` | 按 `instance_id` 去重每实例择优 1 条健康非排水连接，以有界并发（默认 `DEFAULT_BROADCAST_CONCURRENCY = 16`，`.concurrency(1..=256)` 覆盖）在共享总截止预算内扇出：`broadcast` 无 Ack，`broadcast_all` 等各实例 Ack；自动跳过排水实例，返回 `MeshBroadcastReport`（含 `total`、`delivered`、`skipped_draining`、`failed: Vec<MeshBroadcastFailure>` 与 `is_all_delivered()`、`has_failures()`、`is_partial()`），单实例失败记入 `kxed_mesh_broadcast_failure_total`；不可与 `.instance()` 组合 |

### 负载均衡、定向实例与上下文透传

- **连接选路与定向实例**：`ctx.mesh().peer("slug")` 默认在目标服务全部健康非排水连接中按轮询起点综合 `(in_flight, ewma_rtt_us)` 择优选路；链式调用 `.instance("instance-id")` 可将 `call`、`notify`、`notify_ack` 或 `open_stream` 定向到指定实例。
- **元数据与链路透传**：调用自动附加 `x-caller-app`（本机 `app.slug`），并从当前 `AppCtx` 继承 `x-request-id`、`x-tenant-id` 与 W3C `traceparent`，也可用 `.with_meta(k, v)` 追加自定义头；对端经 `MeshCaller` 读取 `peer_slug`、`instance_id`、`request_id`、`traceparent`、`meta` 与 `caller.ctx()`。
- **在线视图与本机句柄**：`ctx.mesh().peers()` 返回连接级 `Vec<MeshPeerInfo>`；`ctx.mesh().instances()` 返回按 `(slug, instance_id)` 聚合的 `Vec<MeshInstanceInfo>`（含 `connections`、`healthy_connections`、`draining`、`in_flight`、`min_rtt_ms`）；`ctx.mesh().bound_addr()`、`local_slug()` 与 `local_instance_id()` 返回本机独立监听地址与身份。

### 按方法限制调用方

`mesh.allow_peers` 控制建链准入，方法级 ACL 在执行处理器前基于握手确认的 `peer_slug` 校验：

- `MeshPlugin::with_allowed_peers("pricing.quote", ["gateway"])` 限定允许调用该 RPC、通知或流方法的对端集合。
- `with_allowed_peers_for(methods, peers)` 批量应用相同限制；同名方法多次登记取交集，显式空集合拒绝全部对端，未登记方法无额外限制。
- 需在处理器内读取应用状态时可使用 `with_call_handler_ctx`、`with_notify_handler_ctx` 与 `with_stream_handler_ctx`。见[对端权限测试](../src/mesh/tests/peer_acl.rs)。

### 多级委托头与归属作用域校验

跨服务代理调用（`A -> B -> C`）时，直接调用方身份取自传输层已验签的 `peer_slug`，最终资产归属与操作人经 `MeshFrame.meta` 中的 `META_ON_BEHALF_OF`（`x-kxed-on-behalf-of`）和 `META_ACTOR_ID`（`x-kxed-actor-id`）透传。默认仅放行 `verified_peer == owner_app` 的直调，跨服务代理必须命中显式 `MeshDelegationGrant`。

- **调用方声明委托**：在 `MeshPeerClient` 上调用 `.on_behalf_of(owner_app, actor_id)` 或 `.with_delegation(Option<&MeshDelegation>)`，框架将目标归属与可选操作人 ID 写入传输层元数据。
- **服务端解析作用域**：处理器调用 `caller.delegation()` 提取传输层委托，或直接调用 `caller.resolve_scope(fallback, grants, resource_type, action, is_known_owner, shared_owner)`（优先采用传输层元数据，缺失时可选回退 `fallback`）解析生效的 `MeshScope`（含 `verified_peer`、`owner_app`、`delegated` 与 `actor_id`）。直调场景可用 `MeshScope::direct`。
- **通配符与公共归属约束**：`MeshDelegationGrant.owner_app` 支持通配符 `WILDCARD_OWNER_APP`（`"*"`），但仅在 `is_known_owner(target_owner)` 为真时匹配；保留公共归属（`shared_owner`，如 `"platform"`）必须显式授权，不会被 `"*"` 隐式放行。
- **资源归属校验**：读写资源前调用 `scope.ensure_owns(resource_owner, allow_shared_owner)` 或 `scope.can_read(resource_owner, allow_shared_owner)`，未匹配时 Fail-Closed 拒绝。见[委托实现](../src/mesh/delegation.rs)。

`MeshScopeError`（`#[non_exhaustive]`）转为 `AppErr` 时统一返回 HTTP `403`：

| `MeshScopeError` 变体 | 机器错误码 | 触发场景 |
| --- | --- | --- |
| `EmptyVerifiedPeer` | `mesh_scope_empty_peer` | 传入的已验签 `peer_slug` 为空 |
| `UnknownOwnerApp` | `mesh_scope_unknown_owner` | 委托目标不在 `is_known_owner` 且不等于 `shared_owner` |
| `DelegationNotGranted` | `mesh_delegation_denied` | 存在跨服务委托但未命中任何允许该 `resource_type:action` 的 `MeshDelegationGrant` |
| `OwnerMismatch` | `mesh_owner_mismatch` | 目标资源的 `owner_app` 与当前生效 `MeshScope.owner_app` 不匹配 |

## 拨号发现、滚动排水与两阶段停机

### 拨号拓扑模式与退避

- **`failover` 模式（默认）**：维持 `connections` 条出站连接，每轮解析并遍历全部 `urls` 与地址。当存在多个候选地址时，单地址建链失败立即快切下一个地址；收到对端 `Drain` 帧后立即预切至下一候选地址，同时保留原连接直至已发出的在途请求完成。
- **`all` 模式**：对 `urls` 中的每个静态 IP 以及 DNS 解析出的全部 A/AAAA 记录，各自维持 `connections` 条并发连接，并按 `mesh.dns_refresh_interval` 周期对账（新增地址自动拉起，消失地址优雅取消；DNS 解析失败或返回空列表时保留现存连接，防瞬断雪崩）。单个 peer 的总连接数受 `MAX_PEER_TOTAL_CONNECTIONS`（`64`）约束。
- **Equal Jitter 指数退避**：建链失败或短命连接断开按 `[backoff / 2, backoff]` 随机抖动退避，倍增至上限 30 秒；健康会话存活达到 1 秒后重置退避，但鉴权失败、白名单拒绝、协议错误与 `InstanceIdConflict` 不重置退避。

### 两阶段优雅停机

1. **停机排水（`Plugin::begin_drain`）**：先取消 `accept_stop` 停止接收新入站连接，向全部在线对端广播 `Drain` 帧（业务侧也可提前调用 `ctx.mesh().begin_drain()`），按 `ctx.slice(0.5, 200ms)` 预算等待本机入站在途请求清零。此阶段保持出站连接可用，确保 HTTP 排水期间的在途业务处理器仍可完成出站 Mesh RPC。
2. **关闭收尾（`drain` / `shutdown`）**：取消 `session_stop`、关闭全部活跃会话并等待独立私网监听器收尾退出，清理在途调用与流状态。

## 机器错误码与失败分类

业务处理函数用 `?` 将 `MeshError` 转为 `AppErr` 时，`call_failure_error_of` 将全部 `NotExecuted` 变体映射为 HTTP `503`。重试前先查机器码：配置错误、白名单拒绝、身份冲突或帧过大须先修正原因；短暂过载或排水可退避重试，`Indeterminate` 仅重试幂等操作，`Settled` 不自动重试。

| `MeshError` 变体 | 机器错误码 | 失败分类 | HTTP 状态码 | 触发场景 |
| --- | --- | --- | --- | --- |
| `NotRegistered` | `mesh_not_registered` | `NotExecuted` | `503` | 未在 `App` 注册 `MeshPlugin` 或 `mesh.enabled = false` |
| `NotStarted` | `mesh_not_started` | `NotExecuted` | `503` | 插件尚未完成启动或已关闭 |
| `PeerOffline` | `mesh_peer_unavailable` | `NotExecuted` | `503` | 目标服务或指定 `instance_id` 当前无在线连接 |
| `PeerDraining` | `mesh_peer_draining` | `NotExecuted` | `503` | 目标服务全部在线实例均处于排水状态 |
| `Overloaded` | `mesh_busy` | `NotExecuted` | `503` | 本端或对端单连接在途数达到 `mesh.max_in_flight` 上限 |
| `AuthFailed` | `mesh_auth_failed` | `NotExecuted` | `503` | 握手 PSK 验签、协议版本、E2E 协商、代次或时间戳校验失败 |
| `PeerNotAllowed` | `mesh_peer_forbidden` | `NotExecuted` | `503` | 对端未命中 `mesh.allow_peers` 或被方法级 ACL 拦截 |
| `InstanceIdConflict` | `mesh_instance_id_conflict` | `NotExecuted` | `503` | 本机通告的 `instance_id` 与对端当前在线存活实例冲突（First-Live-Wins 拒绝） |
| `DuplicateDirection` | `mesh_direction_conflict` | `NotExecuted` | `503` | 检测到与对端双向互拨，当前出站方向按确定性 Tie-Break 让步 |
| `FrameTooLarge` | `mesh_frame_too_large` | `NotExecuted` | `503` | 待发帧（压缩前序列化大小加 18 字节封套预留）超过 `mesh.max_frame_bytes` |
| `Config` | `mesh_config_rejected` | `NotExecuted` | `503` | Mesh 配置非法或调用组合无效（如 `broadcast` 混用 `.instance()`） |
| `Encode` | `mesh_encode_failed` | `NotExecuted` | `503` | 本地请求载荷序列化失败 |
| `Timeout` | `mesh_timeout` | `Indeterminate` | `504` | 本地等待超时或对端返回 `mesh_timeout`，操作可能已执行 |
| `ConnectionLost` | `mesh_connection_lost` | `Indeterminate` | `502` | 请求发出后连接断开或心跳超时，结局未知 |
| `Cancelled` | `mesh_cancelled` | `Indeterminate` | `504` | 调用被本地或对端取消，结局未知 |
| `Remote` | `mesh_remote_failed` | `Settled` | 透传对端状态码（默认 `500`） | 对端处理器返回业务 `AppErr`；回复超限时对端回 `mesh_reply_too_large`（`413`）且会话保持可用 |
| `MethodNotFound` | `mesh_method_not_found` | `Settled` | `404` | 对端未注册对应 RPC 方法、通知主题或流方法 |
| `Decode` | `mesh_decode_failed` | `Settled` | `502` | 对端返回载荷反序列化失败 |
| `StreamClosed` | `mesh_stream_closed` | `Settled` | `502` | 双向流已关闭或被对端取消 |
| `Protocol` | `mesh_protocol_failed` | `Settled` | `502` | 对端发送非法帧、E2E 验签失败或违反 Mesh 协议 |

## 观测指标

`MeshPlugin` 通过标准 `metrics` 导出以下运行期指标：

| 指标名 | 类型 | 标签 | 说明 |
| --- | --- | --- | --- |
| `kxed_mesh_connections` | Gauge | `direction`（`inbound` / `outbound`） | 当前活跃的 Mesh 对等连接数 |
| `kxed_mesh_handshakes_total` | Counter | `result`（`ok` / `rejected` / `replayed` / `instance_conflict` / `duplicate_direction` / `stale_epoch`） | 双向握手成功、拒绝、重放与多副本仲裁拒绝次数 |
| `kxed_mesh_rejects_total` | Counter | `reason`（`ip_not_allowed` / `max_connections` / `handshake_timeout` / `tls_handshake_failed` / `path_mismatch` / `subprotocol_mismatch` / `ws_upgrade_failed` / `not_websocket`） | 独立私网监听器在接入、TLS 或升级阶段拒绝的入站连接次数 |
| `kxed_mesh_sessions_evict_total` | Counter | `reason`（`duplicate_direction` / `slot_reconnect` / `ghost_incarnation`） | 多副本仲裁主动淘汰旧会话的次数 |
| `kxed_mesh_calls_total` | Counter | `direction`、`outcome`（`ok` / `error` / `timeout` / `cancelled` / `forbidden`） | 同步 RPC 调用次数统计 |
| `kxed_mesh_notifies_total` | Counter | `direction`、`ack`（`true` / `false`） | 异步通知收发次数统计 |
| `kxed_mesh_broadcast_failure_total` | Counter | `peer`、`topic` | `broadcast` / `broadcast_all` 扇出时的单实例失败次数 |
| `kxed_mesh_streams_total` | Counter | `direction` | 双向实时流打开次数统计 |
| `kxed_mesh_drains_total` | Counter | `direction` | 本机发出与收到对端 `Drain` 排水通知次数 |
| `kxed_mesh_rtt_seconds` | Histogram | `peer` | 心跳 `Ping`/`Pong` 测得的连接往返延迟分布（秒） |

## 跨应用统一授权同步（`auth-sync`）

要让多个应用共用权限数据，按[跨应用授权同步](AUTH-SYNC.md)登记总台和子站。该页说明[清单传输与滚动更新](AUTH-SYNC.md#大清单与滚动更新)、[总台换库](AUTH-SYNC.md#更换总台或重建数据库)和[远程令牌校验](AUTH-SYNC.md#向总台核验个人访问令牌)。
