# 性能架构对照

kxed 的性能评估覆盖调度、连接、数据移动和持久状态。比较其他项目时，先确认它们减少了什么工作，以及相应的顺序、容量和恢复约束。外部项目的吞吐数字不能直接替代 kxed 的验收。

本文依据官方文档和源码。文档通过 Context7、Exa 查询，代码通过 gh_grep 定位，并用 GitHub API 核对 revision。源码链接固定到具体 commit；设计文章中的版本与当前实现分开说明。资料核对日期为 2026-09-24，kxed 对照基线是 [AWS 验收记录](../docs/verification/2026-09-24-aws.md) 中的代码身份。Fabric 的源码诊断、重构建议和验证条件见 [Fabric 重构评估](FABRIC-REVIEW.md)。

比较范围包括电信运行时、Web 实时通信、actor、网络框架、消息系统、流计算、持久任务和内存数据源。项目的编程模型、投递语义、部署要求和许可分别判断；公开设计资料不等于可以直接作为 kxed 依赖。

| 范围 | 项目或协议 | 对应的设计问题 |
| --- | --- | --- |
| 电信运行时与实时通信 | Erlang/OTP、Phoenix、Phoenix PubSub | 调度单位、分片传输、广播复用、发送阻塞 |
| 分布式 actor | Akka、Apache Pekko、Orleans | 控制流隔离、接收者顺序、激活调度、位置透明 |
| 调度与网络运行时 | Tokio、Tower、Seastar、Netty、Envoy | 工作所有权、执行配额、线程竞争、就绪通知 |
| 低延迟队列与传输 | LMAX Disruptor、Aeron、NATS | 预分配、批量、流控单位、连接分配 |
| RPC 与多路传输 | gRPC/HTTP/2、QUIC、Quinn | 流数量、连接窗口、跨流阻塞、优先级 |
| 消息与流计算 | RabbitMQ、Kafka、Flink | 背压传播、批量数据移动、缓冲与延迟 |
| 集群扩容与失效检测 | EMQX/Mria、memberlist/Lifeguard | 复制拓扑、本机过载与误判死亡 |
| 持久任务与计算 | PowerJob、Ray、Temporal | 批量接纳、执行调度、结果路径、存储依据 |
| 内存数据源 | Valkey、Dragonfly | I/O 并行、分片所有权、事务协调 |

## 指标与合同

- `child/s` 包含业务计算、协调、持久写入与结果读取，不能当作 Redis 命令 QPS。
- 轻量任务用于测量调度容量，固定计算任务用于测量计算成本与扩容。两者使用独立结果表。
- 增加进程时同时记录 runtime 线程和数据源资源。固定总工作量的完成时间与持续负载的饱和吞吐分开测量。
- 缓冲扩大、批量增加和连接增加，都必须同时报告内存、尾延迟和背压行为。
- kxed 持久接纳、至少一次执行、租约与 fencing、图并发及顺序窗口属于比较前提。内存执行或异步持久化的数据不能证明相同合同的性能。

## Erlang/OTP 与 Phoenix

Erlang/OTP 将大量轻量进程交给多个 scheduler 执行。官方效率指南明确指出，只有一个 runnable process 时，增加 scheduler 不能让该进程并行执行。消息通常需要复制；同一节点上的引用计数 binary 和 literal 是例外。跨节点仍要编码、传输、解码，不能把 actor 通信统称为零拷贝。[进程与消息成本](https://www.erlang.org/doc/system/eff_guide_processes.html)。

分布式发送也会受到缓冲背压。`async_dist` 可以避免发送进程被 distribution 阻塞，但需要调用者提供流控或确定的数据量上界，否则会增加内存风险。OTP 的经验是隔离发送者、执行者和缓冲所有权，同时保留容量约束。[分布式信号的阻塞行为](https://www.erlang.org/doc/system/ref_man_processes.html#irregularities)。

OTP 22 引入 distribution 消息分片，允许其他进程的小消息穿插在大消息的片段之间。同一发送进程必须先完成当前分片消息，才能在同一 distribution channel 发送下一条消息；片段本身也必须有序交付。这提供了缩短非抢占传输区间的参考，并没有取消顺序合同。[分片格式](https://www.erlang.org/doc/apps/erts/erl_ext_dist.html#distribution-header-for-fragmented-messages)。

Phoenix Channels 的 fastlane 对同一次广播按 serializer 缓存编码结果，直接投递给 socket 对应进程。需要拦截处理的事件仍走 channel handler。Phoenix PubSub 的 PG2 adapter 按发送进程选择 pool 分区，然后向各节点对应 worker 转发；它不是自动按消息大小分流，也不是按订阅兴趣过滤全部跨节点流量。[fastlane 实现](https://github.com/phoenixframework/phoenix/blob/da518c2f871c3b9049929160c91de87a323b61be/lib/phoenix/channel/server.ex#L94)、[PG2 adapter](https://github.com/phoenixframework/phoenix_pubsub/blob/01cf8ed2d71f9f7798314fe79a766214131238ad/lib/phoenix/pubsub/pg2.ex#L17)。

这些机制对应 kxed 的本机 fanout、共享 `Bytes`、接收分派和执行隔离。kxed 的 Fabric topic 广播已经编码一次并复用帧，不能把 Phoenix fastlane 已体现的这一部分再次列为缺失功能。还需核对上层事件解码、订阅者队列和连接写入是否重复处理相同数据。

Phoenix 2015 年的两百万 WebSocket 测试主要衡量连接容量，测试移除了加入频道后的广播。连接数不能直接证明持续消息吞吐、CPU 计算效率或持久 Task 性能。[原始测试](https://www.phoenixframework.org/blog/the-road-to-2-million-websocket-connections)。

## Actor 的顺序与执行隔离

Akka Artery 和 Apache Pekko 将内部控制消息与用户消息隔离，并可为特定接收者配置大消息通道。大消息通道按 actor 归属选择，避免同一接收者的消息因为大小不同而换通道乱序。序列化和反序列化也可以按接收者稳定分配到多个 lane。更多 lane 会增加异步边界，文档指出单 lane 可以获得更低的轻载延迟。[Akka Artery](https://doc.akka.io/libraries/akka-core/current/remoting-artery.html)、[Pekko Artery](https://pekko.apache.org/docs/pekko/current/remoting-artery.html#performance-tuning)。

Pekko 的 TCP 实现中，一个连接只承载 control、ordinary 或 large 三种 stream 中的一种。这里的隔离实际落到连接，区别于在同一 socket 前设置多个队列。[TCP 实现](https://github.com/apache/pekko/blob/8ef3bf7c6d2048783b9d5706957008910b4ca07d/remote/src/main/scala/org/apache/pekko/remote/artery/tcp/ArteryTcpTransport.scala)。

Orleans 每个 activation 有自己的任务队列，调度时逐项执行，到执行时间配额后重新交给线程池。一个 activation 同时只由一个线程执行，不要求始终在同一个线程。不同 activation 可以并行，执行粒度不绑定为某个远端节点的一整条连接。[调度说明](https://learn.microsoft.com/en-us/dotnet/orleans/implementation/scheduler)、[WorkItemGroup](https://github.com/dotnet/orleans/blob/8bc9fd244427351ad24ccc039a9e7642a42c1cc4/src/Orleans.Runtime/Scheduler/WorkItemGroup.cs#L142)。

对 kxed，应把传输连接所有权与业务执行所有权分开。通用 Ask/dispatch 的计算不能因为来自同一个 peer 就只能在一个 consumer 中运行；Resident 的同 key 顺序和唯一归属则仍由 Resident 保证。采用内部调度分片不要求业务改写为 actor，也不意味着应该整体引入 actor runtime。

## 调度与本机执行

Tokio 的调度设计使用本地工作队列，降低所有 worker 竞争同一队列的成本。当前实现按批窃取任务，并限制连续优先执行 LIFO slot 的次数，兼顾局部性与其他任务的执行机会。2019 年的调度文章解释了减少分配、原子引用和跨线程同步的动机；当前源码用于核对机制，文章中的加速倍数不作为 kxed 的预期收益。[设计说明](https://tokio.rs/blog/2019-10-scheduler)、[批量窃取](https://github.com/tokio-rs/tokio/blob/3930bd182cb18b534a34af86874a427da4a03c45/tokio/src/runtime/scheduler/multi_thread/queue.rs)、[LIFO 公平性](https://github.com/tokio-rs/tokio/blob/3930bd182cb18b534a34af86874a427da4a03c45/tokio/src/runtime/scheduler/multi_thread/worker.rs)。

Tower 把服务是否能够接收请求表示为 `poll_ready`。`Buffer` 会在 ready 时预留队列位置，预留与实际调用之间的间隔会影响其他请求。P2C 从两个可用服务中选择负载较低者，无需每次遍历所有目标。[Buffer](https://github.com/tower-rs/tower/blob/df06d70dbea345facbffb5881fe8647f53bf424d/tower/src/buffer/service.rs)、[P2C](https://github.com/tower-rs/tower/blob/df06d70dbea345facbffb5881fe8647f53bf424d/tower/src/balance/p2c/mod.rs)。

对 kxed 的评估重点是每次执行经过多少队列、唤醒多少 future，以及容量预留持有多久。本机执行路径应独立于跨进程路由测量。增加 `spawn`、异步队列或无锁结构是否有效，取决于工作粒度和竞争成本；不能仅凭结构名称判断。

Seastar 的 shared-nothing 模型让每个 core 持有自己的数据，通过显式消息跨 core 协作。execution stage 聚集同类工作以复用执行路径，并在处理批次时检查是否需要让出执行权；scheduling group 分配不同组件的 CPU 份额。它依赖应用遵守非阻塞执行约束，不是任意 handler 的强制抢占器。[所有权模型](https://seastar.io/shared-nothing/)、[execution stage](https://github.com/scylladb/seastar/blob/dd140c75ca886f846d3e84d91f0bff92177ee59a/include/seastar/core/execution_stage.hh#L239)、[调度组](https://docs.seastar.io/master/split/26.html)。

Netty 限制一次写循环的工作量，耗尽 write quantum 后重新调度，socket 不可写时再等待写就绪。写缓冲用 byte 高低水位表达可写状态。高低水位是反馈信号，调用方仍需响应它；不能把 `isWritable()` 当成自动禁止继续分配。[写循环](https://github.com/netty/netty/blob/cd967a41cc8b930c21286348a526196e8e10a7e1/transport/src/main/java/io/netty/channel/nio/AbstractNioByteChannel.java#L263)、[写水位](https://netty.io/4.2/xref/io/netty/channel/WriteBufferWaterMark.html)。

Envoy 将连接及其处理状态交给单个 worker，配置、统计汇总和日志工作有不同归属。少数长期连接也可能造成 worker 不均衡，因此它另外处理接入连接的分配。这支持减少共享热状态，但不能证明将 kxed 全部改成 thread-per-core 就有收益。[线程模型](https://www.envoyproxy.io/docs/envoy/latest/intro/arch_overview/intro/threading_model)。

LMAX Disruptor 用预分配事件槽和 sequence 协调生产与消费，单生产者与多生产者采用不同实现。busy-spin 的低延迟依赖充足物理核心，不能把额外占用的 CPU 隐藏在吞吐数字外。kxed 的动态 handler、取消和 shutdown 仍需要自己的生命周期合同，不能直接用一个 ring buffer 替换全部 mailbox。[用户指南](https://lmax-exchange.github.io/disruptor/user-guide/)。

## Fabric 连接与流量隔离

NATS 从 v2.10 引入节点间 route 连接池。账户以稳定映射分配到连接，也可以使用专用 route；系统账户默认独立。某条连接断开时，其流量不会临时转到其他连接。这不是对每条消息随机选择 socket，同一账户也不会因连接池扩大而自动分散到全部连接。[v2 Routes](https://docs.nats.io/running-a-nats-service/configuration/clustering/v2_routes)。

NATS writer 使用复用的 `net.Buffers` 聚合输出，在实际 I/O 前释放连接锁，处理部分写入并设置写超时。连接分流、缓冲复用、I/O 与共享状态解耦分别解决不同成本。[writer](https://github.com/nats-io/nats-server/blob/375492dca0ed1b2e08dde1d4814662c33a34303a/server/client.go#L1754)、[账户到连接的映射](https://github.com/nats-io/nats-server/blob/375492dca0ed1b2e08dde1d4814662c33a34303a/server/route.go)。

kxed 的 control、Reply 和应用流量使用独立队列，但仍复用同一 TCP session。writer 开始写入一个 batch 后，要等该 batch 写完才重新调度。这是已确认的执行结构；它对真实混合负载的限制为 `UNKNOWN`。需要同时测量持续 bulk、短 Ask、取消与信用归还，在慢接收端下观察各自的排队时间。

可比较的机制包括限制单次写入工作量、在完整帧边界重新检查优先级，以及按稳定流量类别使用独立连接。连接拆分必须定义顺序范围、取消关联、session 换代、信用预算和重连行为。连接更多不等于容量更高；也不能仅凭 full mesh 的连接数量认定它是瓶颈。

Aeron 按 stream 维护发送位置、消费位置和接收窗口，发送领先过多时 `offer` 返回背压。广播流选择最慢、最快或指定接收组的进度，会得到不同的慢消费者行为。交付给消费方不表示业务处理完成，也不表示已持久化。它适合对照流控机制，不能直接替换 Task 的持久接纳语义。[Aeron 流控](https://github.com/aeron-io/aeron/wiki/Flow-and-Congestion-Control)。

gRPC 复用连接，但 HTTP/2 活跃 stream 达到连接限制后，额外 RPC 仍会在客户端排队。长流也不再参与逐请求负载均衡。换成通用 RPC 库不会自动消除排队，必须重新测量 stream、连接和应用并发预算。[gRPC 性能说明](https://grpc.io/docs/guides/performance/)。

QUIC 提供独立有序 stream，没有跨 stream 的顺序保证，同时受 stream 与 connection 两级流控限制。使用多个 stream 可以隔离流内交付，但不能消除共享连接窗口、拥塞控制和 CPU 调度的竞争。应用还要向实现提供优先级。[RFC 9000 第 2 至 4 节](https://www.rfc-editor.org/rfc/rfc9000.html#section-2)。

Quinn 的相同优先级 stream 默认可使用公平轮转，也允许连续发送同一 stream 以减少小消息的分片和协议成本。两者是在公平性和完成延迟之间取舍，不能把启用 QUIC 视为固定收益。[Quinn 调度配置](https://github.com/quinn-rs/quinn/blob/a577f35bd5bb84beb7d3b7ba36081b88fdde4a5d/quinn-proto/src/config/transport.rs#L148)。

## 背压、缓冲和数据移动

RabbitMQ 将背压沿内部处理链向发布连接传播，以限制快发送者造成的内存增长。同一连接关联多个队列时，连接级限制也会让流量互相影响。应学习其容量反馈如何贯穿组件，而不是只在最后一个 socket 队列设置上限。[流控说明](https://www.rabbitmq.com/docs/flow-control)。

Kafka 以批量记录、统一传输与日志格式、page cache 和文件到 socket 的传输减少重复工作。`sendfile` 针对文件数据，并且 Kafka 开启用户态 TLS 后不使用这条路径。kxed 的内存帧和短 Ask 不能直接获得同样收益；可借鉴的是避免每经过一层都重新编码、复制和发送一次。[设计说明](https://kafka.apache.org/43/design/design/)、[网络线程模型](https://kafka.apache.org/43/implementation/network-layer/)。

Flink 的 buffer debloating 根据消费速率限制在途数据对应的处理时间。过多缓冲可能延迟 checkpoint barrier，过少又可能损失吞吐。对 kxed，信用窗口、byte budget 和 batch 应联合测量，不能仅根据队列是否已满判断容量合理。[网络缓冲调优](https://nightlies.apache.org/flink/flink-docs-stable/docs/deployment/memory/network_mem_tuning/)。

## 复制拓扑和成员稳定性

EMQX/Mria 的 core 节点参与数据写入，replicant 接受异步复制并提供本地读取，写操作转交 core。它减少了扩大读与连接服务时的同步复制参与者，代价是角色划分和一致性条件。这里解决的是数据库复制成本，不能据此认定任何 TCP full mesh 都必须改成星形拓扑。[Mria 架构](https://docs.emqx.com/en/emqx/latest/deploy/cluster/mria-introduction.html)。

Orleans 同样通过固定的一组节点间连接复用大量逻辑实体。kxed 当前最多 32 个节点，全连接共有 `N × (N - 1) ÷ 2` 条无向连接；N=10 是 45 条。应先测连接上的工作量、扇出和竞争，再决定是否需要中继或角色节点。[Orleans 通信模型](https://learn.microsoft.com/en-us/dotnet/orleans/benefits#multiplexed-communication)。

Lifeguard 研究了本机消息处理变慢导致失效检测误判的问题，并将本机健康状态纳入判断。kxed 使用 chitchat 的成员机制，不能直接照搬 SWIM 参数，但需要在高 CPU、慢网络和调度延迟下观察误判、重连和放置变化，避免过载触发额外恢复工作。[Lifeguard 论文](https://arxiv.org/abs/1707.00788)。

## Valkey 与 Dragonfly 的并行模型

Valkey 的 I/O 线程承担连接读写、解析和部分内存释放，减少主线程在网络处理上的工作。其设计保留主线程命令执行，并通过批量预取改善内存访问。增加 I/O 线程与让 Lua 状态修改并行是不同的事情。[I/O 设计](https://valkey.io/blog/unlock-one-million-rps/)、[预取设计](https://valkey.io/blog/unlock-one-million-rps-part2/)、[Valkey 9.0.4 源码](https://github.com/valkey-io/valkey/blob/1cbee84ba69b54c3510597965fc4320ce716a6f4/src/io_threads.c)。

Valkey 的性能方法还区分减少指令数和提高 CPU 执行效率。高频写、低频汇总的计数可以使用线程本地状态，但是否拆分缓存行仍需测量；过度 padding 也可能增加读取成本。[性能方法](https://valkey.io/blog/performance-optimization-methodology-for-valkey/)。

Dragonfly 将数据分片交给不同线程，线程间通过消息协调。单分片且无竞争的事务可以省去全局排队；在满足条件时，同线程执行可以省去消息投递。跨分片操作仍需要事务协调，直接执行也必须避免可挂起回调破坏隔离。[数据分片](https://github.com/dragonflydb/dragonfly/blob/6e3205bd4ee1b95f7420dad1339394df5d66b74e/docs/df-share-nothing.md)、[事务设计](https://github.com/dragonflydb/dragonfly/blob/6e3205bd4ee1b95f7420dad1339394df5d66b74e/docs/transaction.md)、[执行路径](https://github.com/dragonflydb/dragonfly/blob/6e3205bd4ee1b95f7420dad1339394df5d66b74e/src/server/transaction.cc)。

这两种设计不能合并为一个泛化的多线程结论。对 kxed 应分别观察 App CPU、数据源命令执行、I/O、Lua、fsync 和连接等待。当前没有证明 Redis/Valkey 服务端已经饱和，也没有证明替换数据源能消除公共图驱动的串行等待。

## PowerJob 的任务批次与协调

PowerJob 的 `MapProcessor.map` 接收一批 child，通过一次请求交给 TaskTracker；对应持久层提供 `batchSave`。当前源码建议每批不超过 200 个任务，这个值不作为 kxed 的固定批量。[Map API](https://github.com/PowerJob/PowerJob/blob/332179de26b44f0a949f7594ce9f57ee26fb6b27/powerjob-worker/src/main/java/tech/powerjob/worker/core/processor/sdk/MapProcessor.java)、[批量持久化](https://github.com/PowerJob/PowerJob/blob/332179de26b44f0a949f7594ce9f57ee26fb6b27/powerjob-worker/src/main/java/tech/powerjob/worker/persistence/DbTaskPersistenceService.java)。

HeavyTaskTracker 分批查询待派发任务，并根据可用 worker 和线程并发限制派发量。但该路径仍逐项更新派发状态，CommonTaskTracker 使用定时派发；不能把 PowerJob 当作所有阶段都已批量化的低延迟范本。工作节点使用本地 H2，与 kxed 的共享存储租约接管也不等价。[派发实现](https://github.com/PowerJob/PowerJob/blob/332179de26b44f0a949f7594ce9f57ee26fb6b27/powerjob-worker/src/main/java/tech/powerjob/worker/core/tracker/task/heavy/HeavyTaskTracker.java)、[调度周期](https://github.com/PowerJob/PowerJob/blob/332179de26b44f0a949f7594ce9f57ee26fb6b27/powerjob-worker/src/main/java/tech/powerjob/worker/core/tracker/task/heavy/CommonTaskTracker.java)、[H2 存储](https://github.com/PowerJob/PowerJob/blob/332179de26b44f0a949f7594ce9f57ee26fb6b27/powerjob-worker/src/main/java/tech/powerjob/worker/persistence/db/ConnectionFactory.java)。

kxed 的每次 `emit().await` 等待持久接纳。调用者逐个等待时，仅在连接层打开 pipeline 无法消除调用依赖。`MapContext::emit_all` 提供显式批量接纳：整批先在本机校验，再按 64 个 child 与 1 MiB 分块，每块一次存储往返原子接纳；后续块失败时前面的块已持久接纳，重放按相同 ordinal 复用。合同见 [SPEC](../docs/SPEC.md) 第 7.3 节。

## Ray 的数据路径与任务粒度

Ray 把 worker 调度、参数准备和结果传输分开处理。小参数和小结果可以内联在 task RPC 中，大对象通过对象存储和引用传递；避免所有数据都经过同一条存储路径。其 Task Lifecycle 文档明确基于 Ray 2.48，源码中的大小预算另行固定 revision。[任务生命周期](https://docs.ray.io/en/latest/ray-core/internals/task-lifecycle.html)、[结果大小预算](https://github.com/ray-project/ray/blob/6dd8373cdd60ae38ee1fc3f8e59974c31a244056/src/ray/common/ray_config_def.h)。

Ray 明确说明，任务过细时，调度开销可以超过业务计算，批量执行能够摊薄这些成本。这支持按工作粒度测量，而不支持把多个逻辑 child 合并计数后宣称调度器更快。[任务粒度](https://docs.ray.io/en/latest/ray-core/patterns/too-fine-grained-tasks.html)。

kxed 可以评估结果预取、有限缓存和重复编码消除。共享存储仍是持久 Task 的状态依据，RPC 返回和内存缓存不能替代持久提交确认。采用引用传递还会引入结果归属、生命周期和恢复问题，需单独验证。

Temporal 将 Task Queue、worker polling、执行槽和持久工作流状态分开。其不同 Task 类型具有不同持久化约定，例如 Query 与 Nexus Task 使用 sync matching，并由调用方承担相应重试。不能把某条省略队列持久写入的路径直接应用到 kxed 的持久接纳合同。[Task Queue](https://docs.temporal.io/task-queue)、[Worker 执行槽](https://docs.temporal.io/develop/worker-performance/)。

## kxed 的评估项

下表把机制对照转成可证伪的诊断。它不表示已经选定替代实现，也不修改 [BENCH](../docs/BENCH.md) 的验收合同。

| 评估项 | 当前依据 | 有效证据 |
| --- | --- | --- |
| 公共图结果读取 | Map 汇总与 Reduce 按最多 64 条分页，预算不足时逐条读取 | SQL MapReduce 扩容仍明显低于 Redis/Valkey；需要按存储调用数、字节预算和 root 协调耗时分开归因 |
| child 接纳批次 | `emit_all` 每块最多 64 个 child、1 MiB，一次存储往返 | 与 `KXED_TASK_BENCH_EMIT=each` 相同负载的 map 阶段耗时、fsync 批次和完成吞吐；部分失败与重放已有合同测试 |
| 完成通知与轮询 | 完成提示按 TaskId 唤醒结果等待者和父图，领取按 lane 唤醒；丢失提示由 100ms 轮询恢复 | 每次完成唤醒的 waiter 数、查询次数、完成发现延迟和提示丢失后的恢复 |
| 本机队列与执行 | Tokio/Tower 将队列、容量预留和 worker 选择分别处理 | 相同计算核的直接 Tokio、内存 Task 与持久 Task 对照，附队列等待、分配和 CPU |
| Fabric 共享连接 | 优先队列最终写入同一 session，当前批次写完后重新调度 | bulk 与控制流混合时各自的 p99、队列字节、信用等待、慢接收端和退出行为 |
| 数据源执行成本 | Valkey I/O 并行与 Dragonfly 分片并行解决不同成本 | 命令与 Lua 耗时、数据源 CPU、fsync、网络往返和 App 空闲等待的独立归因 |

所有对照使用相同业务结果、相同总资源和明确的持久化配置。新增机制只有在成功结果数量、顺序、容量及故障恢复成立时，吞吐和延迟变化才有解释意义。当前替代设计的端到端收益均为 `UNKNOWN`，需要上述对照才能决定是否采用。
