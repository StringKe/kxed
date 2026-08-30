# Fabric 传输选择

## 产品定位

Fabric 是 kxed runtime 的底层 substrate，不是 Plugin、业务 API 或可单独部署的产品。`FabricKernel` 在 facade 私有默认 assembly 进入 Plugin build 前启动，为 Presence、Event、Task、Mailbox 和 Transport 提供本机投递、成员、session 与背压；全部 Plugin 停止后，Fabric 才用独立 deadline 最后关闭。

N=1 与 N>1 使用同一套 App 和 handler。N=1 的本机投递直接走 mailbox，不进入 socket；增加相同 binary 后，只有显式 Job、result dispatch、Event、push 与 broadcast 需要通过私网 session 到达其他执行面。业务代码不选择 node、不操作成员、不调用 `tell` 或 `ask`。

## 传输结论

kxed 的 Fabric 复用通用基础库，自持有业务语义和协议。产品实现位于 `crates/fabric`：

- 本机路径使用有界 mailbox 和 oneshot，不进入 codec、socket 或 serde。
- 节点间数据面使用 TCP length-prefix，一对活节点一条多路 session。
- `tell` 由条数信用控制；无信用立即返回 `Busy`，不等待业务 handler。
- `ask` 使用 corr 槽、Reply 和 deadline，节点死亡只失败对应 peer 的未完成请求。
- control、Reply 和应用流量分队列调度；普通 batch 在 32 帧、8KiB 或首帧后 1ms 中最先达到的条件触发，`CancelAsk` 以独立 control queue 抢占并立即 flush。Credit 自己在累计 32 条或 1ms 时发送。
- 成员面使用 chitchat 的 UDP transport，成员真相与 TCP session 状态分离。
- `AckBatch` 是显式 opt-in QoS，不改变默认 tell 的信用语义。

这些机制属于底层能力。普通应用可以选择 `kxed` 便利组装，替代 runtime 和底层集成也可以直接依赖 `kxed-fabric`；默认业务表面和 `kxed::prelude` 不暴露 `tell`、`ask` 或 `NodeId`。

## 所有权和数据路径

本机 mailbox、每条 session、inbound/outbound queue、ask/ack table、Reply lane、reader、consumer、writer 与重连 task 都由 `FabricKernel` 持有。正常退出、Plugin 启动失败 rollback 和 `Running` Drop 都遵守 `PluginManager -> FabricKernel` 的释放顺序。Plugin drain/shutdown 共用 12 秒 deadline，Fabric final shutdown 使用随后独立的 3 秒 deadline。

wire item 保留固定 header、destination 与原始 `Bytes` payload 三段所有权，queue budget 按完整 wire bytes 计量。writer 使用有界 vectored I/O 跨 segment 和 frame 推进 partial write，不为每个 peer 深复制 payload，也不把 batch flatten 成第二份大 buffer。reader 只有在 length-prefix、完整 frame 和 codec 都通过后才交付 `Envelope`；EOF 半帧或非法 frame 会拆除 session，不把半条消息交给 handler。

全部路径都有条数与 byte budget。credit、count slot 和 byte permit 在 admission 时一起保留，并由 queued 或 in-flight owner 持有到完成或 drop。成功接纳、mailbox Ack 和业务 handler 完成是三种不同证据；任何一个都不提供 crash durability。

## 为什么没有直接采用 RPC 或 actor 框架

候选必须同时满足以下约束：

- `N=1` 和 `N=N` 使用同一套应用 API，且本机热路径不进网络栈。
- tell 与 ask 是不同语义；tell 不被包装成等待 RPC 返回 `()`。
- 过载按消息条数显式反馈，不能只依赖 TCP 或 QUIC 字节窗口。
- 一条 peer session 多路承载 control、Reply、tell 和 ask。
- 成员变化、连接代际、deadline、graceful shutdown 和可观测性由同一生命周期管理。

| 候选 | 复用价值 | 不作为 Fabric 本体的原因 |
|---|---|---|
| tokio、bytes、flume | runtime、socket、字节和有界 channel | 是实现零件，不定义 kxed 的消息与过载语义 |
| chitchat | UDP gossip、成员代际和 live view | 只负责成员面，不承载业务数据面 |
| quinn | QUIC transport | 证书、stream 和流控不替代 tell 信用与本机短路 |
| tarpc | request/response RPC | 无原生有界 tell；本机仍经过 RPC 调度 |
| tonic / gRPC | unary 和 streaming RPC | 无 kxed tell 语义；过载和本机路径不匹配 |
| remoc | 单连接多路 channel 和 RPC | channel 模型与序列化路径不匹配产品 hot path |
| actor cluster | actor 远程和监督模型 | 会把业务编程模型绑定为 actor |
| Aeron | 高吞吐 transport | 运行和运维模型不符合普通 backend 单二进制部署 |

因此 kxed 复用 tokio、bytes、flume 和 chitchat，自持有 `Envelope`、`Dest`、frame codec、信用、AckBatch、ask table、session 调度和生命周期。

## 安全与可观测性

Fabric TCP 与 chitchat UDP 没有应用层 mTLS 或 gossip HMAC，只能部署在同一应用的可信私网。EC2 用 Security Group 自引用限制 `7900/tcp`、`7901/udp`，Kubernetes 用 NetworkPolicy 限制同 namespace 和 app label；NGINX、Caddy、Gateway API、Ingress 与公网 LoadBalancer 都不得发布这两个端口。

`/metrics` 输出 live process、session、tell、ask、ack、credit、inbound drop 和 failure series。公网入口不路由 `/metrics`，EC2 从 loopback、Kubernetes 从 Pod 网络抓取。Fabric 日志只记录稳定 peer、task 和错误类别，不记录 payload、uid 或应用 body。

## 产品验证

传输结论由顶层 [`benchmark/`](../benchmark/README.md) 直接链接当前产品代码验证，不保留或执行已被替代的 transport prototype。所有命令从仓库根目录运行，并共享根 `Cargo.lock`：

```bash
cargo run --locked --release -p kxed-bench --bin kxed-gates
cargo build --locked --release -p kxed-bench --bins
KXED_N=10 ./target/release/kxed-orchestrator
```

B1-B4b、N=1/2/4/8/10 容量、O1-O6、固定参数、实测结果和证据边界只以 [`BENCH.md`](BENCH.md) 为准。当前工作树缺少 release build、`kxed-gates` 和 `kxed-orchestrator` 的原始输出，因此这些运行时性能与多进程结果是 `UNKNOWN`；只有对应命令退出 0 并保存 revision、环境和原始输出后才能解除。
