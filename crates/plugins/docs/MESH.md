# 内外网双向对等互联（Mesh）

> 属于 [kxed](https://crates.io/crates/kxed) 官方插件（[官网](https://kxed.dev) | [源码](https://github.com/StringKe/kxed)）。

`MeshPlugin`（Cargo feature：`mesh`）用于多个独立 `kxed` 应用之间（同内网、跨云或跨机房公网）建立全双工、对称多路复用的 WebSocket / `wss://` 长连接（路径默认 `/_mesh/v1`，子协议 `kxed-mesh-v1`，线缆协议版本 `1`，帧与业务载荷均采用 `postcard` 二进制编码）。单条或多条池化连接同时承载同步 RPC、异步通知、实例扇出广播与带信用背压的双向实时流，并内置 `wss://` 私有 CA、Nonce 防重放、可选应用层 E2E AEAD 加密、来源 IP/CIDR 白名单、自适应透明压缩与 EWMA RTT 感知负载均衡。

## 适用边界：Fabric 与 MeshPlugin

| 维度 | Fabric（内置） | MeshPlugin（`mesh` feature） |
| --- | --- | --- |
| 适用范围 | 同一应用的多个实例（同一份二进制与 `app.slug`） | 多个不同 `kxed` 应用之间内网互联（各自独立进程与 `app.slug`） |
| 典型场景 | Resident 路由、Task/Event 跨节点分发、Presence 广播 | 服务间同步 RPC、异步事件通知、全实例扇出、双向实时流 |
| 建链拓扑 | 节点间全网状加密 TCP（上限 32 活实例） | 按需配置单向或双向 WebSocket 拨号，建链后双方完全对等 |
| 鉴权机制 | `fabric.psk`（支持 `fabric.psk_accept` 轮换） | `[mesh]` 的 `psk` 与 `previous_psks`（`blake3` keyed-MAC）及 `allow_peers` 白名单 |
| 业务侵入 | 对业务透明，无需手写调用路由 | 业务显式调用 `ctx.mesh().peer("slug")` 并注册处理器 |

## 快速接入

在 `Cargo.toml` 为主包 `kxed` 开启 `mesh` feature：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["mesh"] }
```

在服务端与调用端注册 `MeshPlugin`（同一应用可同时暴露处理器并主动拨号其他服务）：

<!-- 不编译：多应用内网对等互联装配与调用示例 -->
```rust,ignore
use kxed::plugins::mesh::{AppCtxMesh, MeshCaller, MeshPlugin, MeshStream};
use kxed::prelude::*;
use serde::{Deserialize, Serialize};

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
            Ok(PriceResp { cents: if req.sku == "pro" { 9900 } else { 1900 } })
        })
        .with_notify_handler("cache.invalidate", |_caller: MeshCaller, key: String| async move {
            tracing::info!(%key, "invalidate local cache");
            Ok(())
        })
        .with_stream_handler("logs.tail", |_caller: MeshCaller, filter: String, mut stream: MeshStream| async move {
            let _ = filter;
            while let Some(line) = stream.recv::<String>().await? {
                stream.send(&format!("echo:{line}")).await?;
            }
            stream.close()?;
            Ok(())
        });

    App::new().plugin(mesh).run().await
}
```

在任意持有 `AppCtx` 的 HTTP handler、Procedure、Task 或 Mesh 处理器内，经 `AppCtxMesh` 扩展 trait 获取客户端：

<!-- 不编译：经 ctx.mesh() 发起 RPC、通知、广播与双向流示例 -->
```rust,ignore
use kxed::plugins::mesh::AppCtxMesh;
use kxed::prelude::*;
use std::time::Duration;

async fn invoke(ctx: &AppCtx) -> Result<(), AppErr> {
    let billing = ctx.mesh().peer("billing");

    // 同步 RPC（支持自定义超时与元数据）
    let quote: PriceResp = billing
        .timeout(Duration::from_secs(3))
        .with_meta("x-tenant", "acme")
        .call("pricing.quote", &PriceReq { sku: "pro".into() })
        .await?;

    // 异步通知（发后即忘 / 等待对端 Ack / 扇出至目标服务全部在线实例）
    billing.notify("audit.log", &"created".to_string()).await?;
    billing.notify_ack("cache.invalidate", &"sku:pro".to_string()).await?;
    let report = billing.broadcast_all("cache.invalidate", &"all".to_string()).await?;
    let _ = (quote, report.is_all_delivered());

    // 双向实时流
    let mut stream = billing.open_stream("logs.tail", &"warn".to_string()).await?;
    stream.send(&"hello".to_string()).await?;
    let _reply: Option<String> = stream.recv().await?;
    stream.close()?;
    Ok(())
}
```

## 配置键与默认值（命名空间 `mesh`）

`MeshConfig` 实现 `ConfigSection`（命名空间 `"mesh"`），并在 `config show` 中自动对 `psk` 与 `previous_psks` 脱敏。也可在装配期通过 `MeshPlugin::new().with_config(cfg)` 显式覆盖配置段。

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `enabled` | `false` | 是否启用 `MeshPlugin`；为 `false` 时不挂载端点也不启动拨号器 |
| `path` | `"/_mesh/v1"` | 入站 WebSocket 挂载路径（常量 `DEFAULT_MESH_PATH`），须为非根规范路径（以 `/` 开头，不含尾斜杠、`.`/`..` 或 `%XX` 转义）；非 WS GET 请求返回 `426 Upgrade Required` |
| `psk` | `null` | 预共享密钥（`SecretString`），`enabled = true` 时必填且长度至少 32 字节（`MIN_PSK_BYTES`） |
| `previous_psks` | `[]` | 历史预共享密钥列表，仅用于握手验签，每项长度同样至少 32 字节，用于无停机密钥轮转 |
| `allow_peers` | `[]` | 允许接入的对端 `app.slug` 白名单；为空数组时允许任意通过 PSK 验签的实例 |
| `allow_ips` | `[]` | 入站来源 IP / CIDR 白名单（支持 IPv4/IPv6、自动规整 IPv4-mapped IPv6）；为空时不限来源，非空时取 `ClientIp`（配 `SecurityPlugin` `trusted_proxy` 时取可信代理还原的真实客户端 IP，不可信对端伪造转发头一律忽略）在升级前拒绝未命中请求（HTTP `403`） |
| `require_tls` | `false` | 是否强制 TLS；为 `true` 时校验阶段拒绝任何 `ws://` 出站 URL，且入站仅接受经 HTTPS/TLS 或受信任代理 `X-Forwarded-Proto: https` 接入的请求（否则回 `426`） |
| `tls_ca_pem` | `null` | 可选自定义 PEM 根证书（X.509），叠加于 `webpki-roots` 之上，用于跨云私有 CA 或自签证书 `wss://` 校验 |
| `e2e_encryption` | `false` | 是否开启应用层端到端 AEAD 加密（ChaCha20-Poly1305）；开启后两端须同时开启，握手后由匹配 PSK 与双方 nonce 派生出双向独立会话密钥，穿透不可信 CDN/反代且明文帧 fail-closed 断连 |
| `dial_timeout` | `"5s"` | 出站 TCP / TLS / WebSocket 建链总超时，必须大于 0 |
| `handshake_timeout` | `"5s"` | 双向 Hello 握手超时，必须大于 0，超时立即断连抵御慢速连接攻击 |
| `heartbeat_interval` | `"10s"` | `Ping` 心跳发送周期，必须大于 0；连续 `3 * heartbeat_interval` 未收到任何帧即判定断连，并经 `Pong` 更新 EWMA RTT |
| `reconnect_backoff` | `"500ms"` | 出站拨号断线重连初始退避时长，必须大于 0，每次失败按 Equal Jitter 指数退避倍增至上限 30 秒 |
| `default_call_timeout` | `"10s"` | 同步 RPC 与带确认通知的默认超时，必须大于 0 |
| `max_frame_bytes` | `65536` | 单帧最大字节数（`DEFAULT_MAX_FRAME_BYTES`），允许范围 `1024..=65536`（`MIN_FRAME_BYTES` 至 64 KiB） |
| `max_in_flight` | `256` | 单条连接最大在途请求数（`DEFAULT_MAX_IN_FLIGHT`），必须大于 0，超限拒绝新请求并返回 `Overloaded` |
| `max_connections` | `256` | 入站最大并发连接上限（`DEFAULT_MAX_CONNECTIONS`），必须大于 0，超限拒绝新入站连接（HTTP `503`） |
| `stream_initial_credits` | `32` | 每条双向流初始信用窗口（`DEFAULT_STREAM_INITIAL_CREDITS`），必须大于 0 |
| `compression_threshold_bytes` | `1024` | 自适应透明帧压缩阈值（`DEFAULT_COMPRESSION_THRESHOLD_BYTES`，`0` 关闭）；业务帧字节数不小于阈值且压缩后更小时启用 Deflate 封套（先压缩后加密），解压严格受 `max_frame_bytes` 上限保护防压缩炸弹 |
| `instance_id` | `null` | 本实例对外通告的稳定标识；省略或为空时启动期自动生成 UUIDv4 |
| `peers` | `{}` | 主动拨号的对端服务表（`BTreeMap<String, MeshPeerConfig>`），每项包含 `urls: Vec<String>`（须以 `ws://` 或 `wss://` 开头）与 `connections: usize`（默认 `1`，范围 `1..=16`，支持跨云多连接池化） |

典型 TOML 配置示例：

```toml
[app]
slug = "gateway"

[mesh]
enabled = true
path = "/_mesh/v1"
psk = "${MESH_PSK}"
previous_psks = []
allow_peers = ["billing", "inventory"]
heartbeat_interval = "10s"
reconnect_backoff = "500ms"
default_call_timeout = "10s"
max_frame_bytes = 65536
max_in_flight = 256
stream_initial_credits = 32

[mesh.peers.billing]
urls = ["ws://billing-1.internal:8080/_mesh/v1", "ws://billing-2.internal:8080/_mesh/v1"]
```

## 双向握手鉴权与 PSK 无停机轮转

建链后双方在 5 秒握手窗口内互发 `Hello` 帧，包含 `protocol_version`、`app_slug`、`instance_id`、`timestamp_ms`、16 字节随机 `nonce` 与 32 字节 `blake3` keyed-MAC（上下文 `"kxed-mesh-v1-hello-mac"`）。校验规则如下：

1. 核对 `protocol_version == MESH_PROTOCOL_VERSION`（当前为 `1`）且 `app_slug`、`instance_id` 非空。
2. 核对对端时间戳与本机系统时钟偏差不超过 60 秒，并通过有界防重放窗口（125 秒 TTL 覆盖完整 `±60s` 偏差窗、上限 16,384 条）拦截重复 `(app_slug, nonce)` 重放（记入 `kxed_mesh_handshakes_total{result="replayed"}`）。
3. 使用主 `psk` 与 `previous_psks` 依次计算 MAC 并执行常量时间比对，全部不匹配则回发 `HelloReject` 并返回 `MeshError::AuthFailed`。
4. 若本地配置了非空 `allow_peers`，校验对端 `app_slug` 位于白名单内，否则返回 `MeshError::PeerNotAllowed`；出站拨号时同时校验对端回发的 `app_slug` 与本地 `peers.<slug>` 配置名严格一致。

生产环境轮转 PSK 按三步执行，全程不断流：

1. 在所有应用配置中将当前 `psk` 复制到 `previous_psks`，将新密钥写入 `psk`，滚动发布各应用。
2. 新旧实例并存期间，新实例用新 `psk` 签名、可同时验签新旧密钥；旧实例用旧 `psk` 签名，握手全部通过。
3. 全部实例完成上线后，清空 `previous_psks` 并再次滚动发布。

### 与 `SecurityPlugin` 同端口及反向代理协同

- **CSWSH `Origin` 自动精确豁免**：同应用同时注册 `SecurityPlugin`（默认 `security.cors.enforce_websocket_origin = true`）与已启用的 `MeshPlugin` 时，`SecurityPlugin` 自动对 `mesh.path`（默认 `/_mesh/v1`）执行精确路径豁免，使无 `Origin` 头的服务端 Mesh 拨号直接通过，同时 Livecell、`/admin` 与其他浏览器 WebSocket 继续受完整 CSWSH 保护，路径穿越（`/_mesh/v1/../ws`）、百分号伪装（`/%5fmesh/v1`）、尾斜杠与前缀混淆（`/_mesh/v1_evil`）仍被 403 拦截。
- **反代后 `allow_ips` 与 `require_tls`**：位于 Nginx 等反向代理后方时，在 `[security.trusted_proxy]` 配置 `policy = "forwarded_headers"` 与代理 `cidrs`（如 `["127.0.0.1/32"]`）；`MeshPlugin` 的 `allow_ips` 与 `require_tls` 直接复用 `SecurityPlugin` 校验后注入的 `ClientIp` 与 `RequestScheme`，直连或来自非可信网段的伪造 `X-Forwarded-For` / `X-Real-IP` / `X-Forwarded-Proto` 绝不采信。

## 正向与反向双向调用

握手成功后，主动拨号方（`MeshDirection::Outbound`）与被动接收方（`MeshDirection::Inbound`）在同一条全双工 WebSocket 上完全对等：

- **NAT 友好单向建链**：若服务 A 位于私网或防火墙后无法被 B 直接访问，只需由 A 主动拨号连入 B；连接建立后，B 可直接通过 `ctx.mesh().peer("a")` 反向发起 RPC、通知、广播或打开双向流，复用同一条连接。
- **负载均衡与定向路由**：`ctx.mesh().peer("slug")` 默认在目标服务的全部健康非排水连接中按轮询起点综合 `in_flight` 与心跳测得的 EWMA RTT（优先低在途，同等在途优先低延迟）选路；需要命中特定实例时，链式调用 `.instance("instance-id")`。
- **上下文与链路透传**：每次调用自动附加 `x-caller-app`（本地 `app.slug`），并从当前 `AppCtx` 自动继承 `x-request-id` 与 W3C `traceparent`；对端在处理器参数 `MeshCaller` 中读取 `peer_slug`、`instance_id`、`request_id`、`traceparent`、`meta` 及 `caller.ctx()`（可在处理器内部继续反向调用其他服务）。
- **在线视图查询**：调用 `ctx.mesh().peers()` 返回排序后的 `Vec<MeshPeerInfo>`（含 `slug`、`instance_id`、`direction`、`draining`、`in_flight`、`rtt_ms`），`ctx.mesh().local_instance_id()` 返回本实例标识。

## 同步 RPC、异步通知与双向实时流

### 同步 RPC（`with_call_handler` / `call`）

- 服务端通过 `MeshPlugin::with_call_handler(method, |caller: MeshCaller, req: Req| async move { .. })` 注册处理器，返回 `Result<Resp, AppErr>`。
- 调用端通过 `peer.call::<Req, Resp>(method, &req).await` 发起调用，受 `timeout`（默认 `default_call_timeout`）约束。
- 调用超时或调用端 Future 被 drop 时，客户端自动向对端发送 `Cancel` 帧，触发对端任务取消令牌，及时释放算力。

### 异步通知与实例扇出（`with_notify_handler` / `notify` / `notify_ack` / `broadcast_all`）

- 服务端通过 `MeshPlugin::with_notify_handler(topic, |caller: MeshCaller, evt: Evt| async move { .. })` 注册处理器。
- `notify(topic, &evt)` 发后即忘，不等待对端执行回执。
- `notify_ack(topic, &evt)` 等待对端处理完成后回发 `Ack` 帧，处理器返回的 `AppErr` 会以 `MeshError::Remote` 传回调用端。
- `broadcast_all(topic, &evt)` 按 `instance_id` 去重（同实例多连接优先选非排水连接）向目标服务的全部在线实例并发发送带 `Ack` 的通知，返回 `MeshBroadcastReport`（含 `total`、`delivered`、`failed: Vec<MeshBroadcastFailure>` 与 `is_all_delivered()`）。

### 双向实时流（`with_stream_handler` / `open_stream` / `MeshStream`）

- 服务端通过 `MeshPlugin::with_stream_handler(method, |caller: MeshCaller, req: Req, stream: MeshStream| async move { .. })` 注册流处理器；调用端用 `peer.open_stream(method, &req).await` 打开流。
- `MeshStream` 提供 `send` / `send_bytes`、`recv` / `recv_bytes`、`close`、`close_with_error`、`is_closed`、`stream_id`，以及 `split() -> (MeshStreamSender, MeshStreamReceiver)` 以便并发读写。
- **信用背压**：每条流初始拥有 `stream_initial_credits` 份发送信用；接收端每消费 `max(1, initial_credits / 2)` 条消息自动回发 `StreamCredit` 补充窗口，防止慢消费方导致内存无界增长。
- **关闭与取消传播**：显式调用 `close()` 发送 `StreamClose`，对端 `recv()` 读完剩余消息后返回 `Ok(None)`；若未显式关闭即 drop `MeshStream`（及拆出的所有半部），自动向对端发送 `Cancel` 帧。

## 滚动排水联动与断线重连

`MeshPlugin` 深度接入 `kxed` 两阶段优雅停机生命周期：

1. **停机排水（`Plugin::begin_drain`）**：收到停机信号时自动标记本机进入排水态，向全部已连接对端发送 `Drain` 控制帧，并按 `ctx.slice(0.5, 200ms)` 切分预算等待本机入站在途请求清零。业务侧也可在流量摘除前主动调用 `ctx.mesh().begin_drain()` 提前广播排水。
2. **自动切流**：对端收到 `Drain` 帧后立即将该连接标记为 `draining = true`，后续新请求自动避开该实例并切到同服务的其他健康实例；若全部实例均处于排水态则返回 `MeshError::PeerDraining`（`NotExecuted`），同时已发出的在途请求仍在原连接上正常完成。
3. **关闭收尾（`drain` / `shutdown`）**：取消停止令牌并关闭所有活跃连接，清理在途回调与流状态。
4. **断线指数退避重连**：出站拨号器在建链失败或会话断开后，按 `peers.<slug>.urls` 列表轮询切换地址并执行指数退避重连（初值 `reconnect_backoff`，每次倍增至上限 30 秒；任一连接成功建立后退避重置为初值）。

## 机器错误码与失败分类

`MeshError` 实现 `CallFailure` 与 `Into<AppErr>`，可在业务 handler 中直接 `?` 传播。错误严格区分为 `NotExecuted`（确定未执行，可安全退避重试）、`Indeterminate`（可能已执行，仅幂等操作可重试）与 `Settled`（确定失败，不重试）：

| `MeshError` 变体 | 机器错误码 | 失败分类 | HTTP 状态码 | 触发场景 |
| --- | --- | --- | --- | --- |
| `NotRegistered` | `mesh_not_registered` | `NotExecuted` | `500` | 未在 `App` 上注册 `MeshPlugin` 或 `mesh.enabled = false` |
| `NotStarted` | `mesh_not_started` | `NotExecuted` | `503` | 插件尚未完成启动或已关闭 |
| `PeerOffline` | `mesh_peer_unavailable` | `NotExecuted` | `503` | 目标服务或指定 `instance_id` 当前无在线连接 |
| `PeerDraining` | `mesh_peer_draining` | `NotExecuted` | `503` | 目标服务全部在线实例均已进入排水状态 |
| `Overloaded` | `mesh_busy` | `NotExecuted` | `503` | 本端或对端单连接在途数达到 `max_in_flight` 上限 |
| `AuthFailed` | `mesh_auth_failed` | `NotExecuted` | `401` | 握手 PSK 验签、协议版本、时间戳或首帧校验失败 |
| `PeerNotAllowed` | `mesh_peer_forbidden` | `NotExecuted` | `403` | 对端 `app_slug` 不在本地 `allow_peers` 白名单中 |
| `FrameTooLarge` | `mesh_frame_too_large` | `NotExecuted` | `413` | 编码后帧大小超过 `max_frame_bytes` 上限 |
| `Config` | `mesh_config_rejected` | `NotExecuted` | `400` | Mesh 配置项缺失或非法 |
| `Encode` | `mesh_encode_failed` | `NotExecuted` | `400` | 本地请求载荷序列化失败 |
| `Timeout` | `mesh_timeout` | `Indeterminate` | `504` | 请求已发出但在超时窗口内未收到回复，结局未知 |
| `ConnectionLost` | `mesh_connection_lost` | `Indeterminate` | `502` | 请求已发出后底层连接断开或心跳超时，结局未知 |
| `Cancelled` | `mesh_cancelled` | `Indeterminate` | `504` | 调用被本地或对端取消，结局未知 |
| `Remote` | `mesh_remote_failed` | `Settled` | 透传对端状态码（默认 `500`） | 对端处理器明确返回业务 `AppErr` |
| `MethodNotFound` | `mesh_method_not_found` | `Settled` | `404` | 对端未注册对应 RPC 方法、通知主题或流方法 |
| `Decode` | `mesh_decode_failed` | `Settled` | `502` | 对端返回载荷反序列化失败 |
| `StreamClosed` | `mesh_stream_closed` | `Settled` | `502` | 双向流已关闭或被对端取消 |
| `Protocol` | `mesh_protocol_failed` | `Settled` | `502` | 对端发送非法帧或违反 Mesh 协议 |

## 观测指标

`MeshPlugin` 通过标准 `metrics` 导出以下运行期指标：

| 指标名 | 类型 | 标签 | 说明 |
| --- | --- | --- | --- |
| `kxed_mesh_connections` | Gauge | `direction`（`inbound` / `outbound`） | 当前活跃的 Mesh 对等连接数 |
| `kxed_mesh_handshakes_total` | Counter | `result`（`ok` / `rejected` / `replayed`） | 双向握手成功、拒绝与重放拦截次数 |
| `kxed_mesh_calls_total` | Counter | `direction`、`outcome`（`ok` / `error` / `timeout` / `cancelled`） | 同步 RPC 调用次数统计 |
| `kxed_mesh_notifies_total` | Counter | `direction`、`ack`（`true` / `false`） | 异步通知收发次数统计 |
| `kxed_mesh_streams_total` | Counter | `direction` | 双向实时流打开次数统计 |
| `kxed_mesh_drains_total` | Counter | `direction` | 本机发出与收到对端 `Drain` 排水通知次数 |
| `kxed_mesh_rtt_seconds` | Histogram | `peer` | 心跳 `Ping`/`Pong` 测得的连接往返延迟分布（秒） |

## 跨应用统一身份与 RBAC（`mesh-iam`）

启用可选 feature `mesh-iam`（按需叠加 `mesh-iam-sql` 或 `mesh-iam-redis`）可在 `MeshPlugin` 之上构建 **Hub-Spoke 跨应用统一身份、权限字典与 RBAC 体系**，未开启时零默认依赖与零运行开销。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["mesh-iam"] }
# 持久化后端按需二选一或同时启用（`mesh-iam-redis` 已纳入 `cluster-backends`）：
# kxed = { version = "0.0.19-alpha", features = ["mesh-iam-sql", "seaorm-sqlite"] }
# kxed = { version = "0.0.19-alpha", features = ["mesh-iam-redis"] }
```

### Hub（总台）与 Spoke（子站）装配

- **Hub（总台）**：通过 `MeshPlugin::new().with_iam_hub(hub)` 挂载显式 `MeshIamHub`，或使用延迟装配方法 `with_iam_hub_sql()`（`mesh-iam-sql`，在 `start` 阶段自动从 `SeaOrmPlugin` 取连接并幂等建表）与 `with_iam_hub_redis()`（`mesh-iam-redis`，在 `start` 阶段自动从 `RedisPlugin` 取连接池并按 `app.slug` 隔离）。三者均自动注册 `iam.register_app`、`iam.resolve_access`、`iam.list_apps`；经 `AppCtxMeshIam::iam_hub()` 写入授权、撤销单条授权或封号后，自动向全部已注册在线子站扇出 `iam.invalidate` 毫秒级失效通知（同步更新目标站权限与其他子站侧栏 `accessible_apps` 导航）。
- **Spoke（子站）**：通过 `MeshPlugin::new().with_iam_spoke(spoke)` 挂载 `MeshIamSpoke`（配置 `hub_peer`、`AppManifest`、`cache_ttl` 默认 60 秒、`max_cache_entries` 默认 10,000），启动后后台自动向 Hub 注册与断线重连注册应用清单与权限字典，并自动监听 `iam.invalidate` 通知按 `(user_id, tenant_id)`、`user_id` 或全量精准驱逐本地 Moka 缓存。业务侧单组织可直接调用 `ctx.resolve_mesh_access(user_id).await` 与 `ctx.iam_spoke()?.accessible_apps(&mesh, user_id)`（多租户显式使用 `resolve_mesh_access_in_tenant` / `accessible_apps_in_tenant`，命中缓存零网络开销），获取可直接映射为 Fly 侧栏 `AppLink` 的 `Vec<AccessibleApp>`。

### 存储后端（内存 / SQL / Redis & Valkey）

| 后端 | Feature | 说明 |
| --- | --- | --- |
| `MemoryIamStore` | `mesh-iam` | 默认进程内 `RwLock` 内存实现，无外部数据库依赖，适用于单机总台与测试 |
| `SqlIamStore` + `iam_migrations()` | `mesh-iam-sql` | 基于 SeaORM 建表 `kxed_mesh_iam_apps`、`kxed_mesh_iam_roles` 与 `kxed_mesh_iam_user_roles`，兼容 SQLite、PostgreSQL、MySQL 与 TiDB |
| `RedisIamStore` | `mesh-iam-redis`（或 `cluster-backends`） | 基于 `RedisPool`（`fred`），原生兼容 **Redis 与 Valkey**（RESP2/RESP3 及 Cluster）；支持 `for_app(pool, app_slug)` 与 `with_prefix(...)` 命名空间隔离，使用 `<prefix>:apps` Hash、`<prefix>:roles` Hash、`<prefix>:role_assignees:<role_id>` / `<prefix>:bound_users` Set，以及带同槽位 Cluster hash tag 的 `<prefix>:{user:<escaped>}:roles:<tenant_id>` 与 `<prefix>:{user:<escaped>}:user_tenants` Set 索引，角色写入/删除与用户角色分配/撤销均通过原子 Lua 脚本完成，版本号严格单调且零 `KEYS *` 扫描 |

### `IamError` 机器错误码

`IamError`（`#[non_exhaustive]`）实现 `CallFailure` 与 `Into<AppErr>`：

| `IamError` 变体 | 机器错误码 | 失败分类 | HTTP 状态码 | 触发场景 |
| --- | --- | --- | --- | --- |
| `NotRegistered` | `mesh_iam_not_registered` | `Settled` | `500` | 当前实例未挂载 Hub 或 Spoke 角色 |
| `InvalidInput` | `mesh_iam_rejected` | `Settled` | `400` | `user_id`、`tenant_id`、`app_slug` 或 `role` 为空或非法 |
| `Forbidden` | `mesh_iam_forbidden` | `Settled` | `403` | 主体无权访问目标应用或缺少所需权限 |
| `Unavailable` | `mesh_iam_unavailable` | `NotExecuted` | `503` | 总台或 Redis/Valkey 存储暂不可用 |
| `Storage` | `mesh_iam_failed` | `Settled` | `500` | 数据库读写或 JSON 编解码失败 |
| `Mesh` | `mesh_iam_unavailable` / `mesh_iam_failed` | 透传底层 `MeshError::class()` | `503` / `504` / `502` | 底层 Mesh RPC 或通知传输错误 |
