# Fabric 重构评估

Fabric 优先需要处理通用 dispatch 的负载反馈和执行隔离，其次是共享连接上的流量竞争、全局请求表及发送热路径的同步成本。传输协议替换必须作为独立对照，不能代替对这些内部结构的修正。

本评估核对的源码基线为 `8821bfbafddaaae95b12b56a40f539c0993d63c0`。已有实测数据见 [benchmark](README.md)，外部实现与完整来源见 [架构对照](ARCHITECTURE.md)。下面的源码事实已经静态核对，新增方案的性能收益均为 `UNKNOWN`。这份评估不改变 [现行传输合同](../docs/FABRIC-TRANSPORT.md)。

## 定位与不可丢失的语义

业务仍使用一份代码、一个 binary 和同一套 API。增加进程只增加执行面，业务不选择 NodeId、连接或调度分片。Fabric 继续拥有成员、传输、放置视图和背压，Task 继续拥有持久任务语义，Resident 继续拥有实体状态与执行顺序。

必须保留本机短路、有界内存、取消、deadline、session 换代、退出回收、接纳与执行结果的区别，以及 `Interrupted` 的结果未知语义。Task 的持久接纳、租约、fencing 和至少一次执行不由 Fabric Ack 替代。

每对节点一个 TCP session 是现有实现及合同中的选型条件，不是同一业务 API 的必然要求。连接数、调度单位和内部数据结构可以重新评估。涉及 wire、顺序范围或部署拓扑的改变，需要在方案和实测证据齐备后确认。

## 已确认的结构与优先级

| 优先级 | 源码事实 | 对应影响 | 重构方向 |
| --- | --- | --- | --- |
| 第一批 | dispatch 用 `least_busy()`；负载生产者只读取 TaskService；相同深度按 NodeId 选择 | 纯 dispatch 的在途计算没有进入该负载反馈，平局会集中选中同一节点 | 独立记录 dispatch 执行负载与发起方在途预留；比较局部优先、分散平局和 P2C |
| 第一批 | 本机一个 consumer、每条远端 session 一个 consumer，各自在 `FuturesUnordered` 中直接 poll Ask handler | 同一 consumer 内通用 handler 的 CPU 工作不能并行使用多个核；同步处理也延迟同 consumer 的其他工作 | 分开传输接收与业务执行；有界执行调度和明确的每轮工作配额 |
| 第二批 | control、Reply 和应用队列最终复用一个 socket；当前批次写完后才重新选择队列 | 新到的紧急帧无法越过已经进入当前写批次或内核发送缓冲的数据 | 完整帧边界调度、限制一次写入工作量；再比较独立连接 |
| 第二批 | peer 的应用流量共享 256 条信用，另有 byte budget；bulk 保留 32 条信用给其他流量 | 既有保护不能保证任意业务类别之间的公平，条数也不能代表字节或执行成本 | 联合测量按类别的信用、字节和执行槽；独立流预算需定义 wire 合同 |
| 第二批 | 全进程 Ask 表使用一个 Mutex，登记同时维护 HashMap 与 deadline heap；session 失效时按 owner 筛选全表 | 多 peer 请求与完成竞争同一热点；清理成本可能影响健康 peer | 比较按 peer/分片持有请求表与截止时间索引，保留全局容量上限 |
| 第二批 | 远端发送查找全局 session map 后还会进入 session 发送锁 | 多生产者存在重复同步与引用操作 | 在成员变更时发布可用路由快照，减少逐消息查找，保留代际与关闭校验 |
| 第三批 | topic 广播已编码一次并复用帧，payload 已分段并通过 vectored I/O 写出 | 不能再用增加零拷贝或批量概括问题；剩余成本可能在头部分配、通知、上层解码和 fanout | 按分配次数、复制字节和唤醒次数定位后缩减实际重复工作 |
| 独立验证 | 本机 CPU、失效检测、重连、放置探测和业务传输共同影响集群稳定 | CPU 饱和或慢 peer 可能放大恢复与重连工作，当前贡献未知 | 混合负载下测本机调度延迟、误判和重连，不先扩大超时掩盖问题 |

优先级表示修复与实验的顺序，不表示已证明某项占据最多耗时。HTTP 的同机裸 Axum 对照也有扩容平台期，持久 Task 的存储路径有独立等待；不能把整个系统的损失都归给 Fabric。

## 通用 dispatch 的调度闭环

调用链为 `dispatch_route()` -> `FabricHandle::least_busy()` -> 本机调用或远端 Ask。`least_busy()` 比较本机与缓存远端候选的 `(queue_depth, NodeId)`；远端候选本身也按同一规则取最小值。负载采样器只调用 `TaskService::queue_depth()`，其内容是 Task 的 ready、running 与 remote running 数量。[调用入口](../crates/kxed/src/mailbox/dispatch.rs#L144)、[选路](../crates/fabric/src/handle/delivery/mod.rs#L317)、[远端候选](../crates/fabric/src/handle/routing.rs#L105)、[采样器](../crates/kxed/src/assembly/view.rs#L48)、[Task 计数](../capabilities/task/src/runtime/shared_pools.rs#L122)。

由此可以确定，在成员视图收敛、节点资格相同、Task 深度相同而只有 dispatch 工作时，现有反馈不会因 dispatch 变忙而增加该节点的负载值。这是负载模型的缺口。热点造成的实际损失为 `UNKNOWN`，需要记录每个实例完成的 dispatch 数和 CPU 时间。

Task adapter 已按远端快照深度加本机在途预留选择候选，因此这一结论不能套用到所有 Task。共享存储领取和亲和 HRW 也有各自的规则。[Task adapter](../crates/kxed/src/assembly/task_adapter/mod.rs#L41)。

建议让 dispatch 的排队、执行和发起方预留参与它自己的选路，避免重复计入 Task 负载。平局采用局部优先或分散选择，不能总由 NodeId 决定。P2C 是对照候选；当前只有至多 32 个节点，线性扫描本身是否昂贵需要测量。HRW 亲和和 Resident owner 不参与这种随机选择。

## 执行单位与故障隔离

本机 worker 和远端 consumer 把 Ask future 加入各自的 `FuturesUnordered`。这个容器提供同一任务内的并发推进，不把每个 future 自动交给独立线程。通用 dispatch 的生成代码直接 await 业务函数，因此它的计算沿这条路径执行。[本机 worker](../crates/fabric/src/handle/lifecycle/tasks.rs#L169)、[远端 consumer](../crates/fabric/src/session/read.rs#L266)、[handler 调用](../crates/fabric/src/session/ask.rs#L77)、[dispatch 展开](../crates/macros/src/expand/dispatch.rs#L133)。

这一结构限定了来自同一个 consumer 的 CPU 并行度。Tokio 可以在不同次 poll 之间移动该任务，但不会同时在多个线程 poll 同一个任务。Erlang/OTP 的多个 runnable process、Orleans 的独立 activation 和 Seastar 的所有权分片，都提示执行单位应更接近业务独立性，不能只按网络来源划分。

建议由有界执行调度持有通用 Ask 的任务和完成结果，consumer 负责解析后接纳与转交。完成、取消、panic 和 shutdown 都必须回收对应执行任务及 permit。Tell 的入队顺序和 Resident 的同 key 顺序不能因并行化改变。短 handler 的额外调度成本要与直接 poll 对照，不能无条件为每条消息增加多层队列。

持久 Task 的远端 handler 已通过 Task runtime 单独 spawn，并持有自己的配额和取消 token。Event 也有按订阅者启动的 runner。它们不等于通用 dispatch 的执行路径；重构不应重复建立第二套执行池。[Task 独立执行](../capabilities/task/src/service/remote.rs#L127)、[Event runner](../capabilities/event/src/plugin.rs#L73)。

现有 Task 扩容基线每个实例使用一个 Tokio 线程，不能验证同一实例多线程下的上述差别。执行隔离对照必须加入单个 receiver 的多线程档位，并同时保留相同总 CPU 资源的比较。

## 连接与流量类别

Fabric 已有控制队列和 Reply 优先队列。writer 开始 `write_frame_set_all()` 后会持续推进当前帧集，结束后才回到优先级选择。`read_frame()` 也必须拿到一帧全部字节才能解码。[writer](../crates/fabric/src/session/write/mod.rs#L81)、[部分写处理](../crates/fabric/src/session/write/vectored.rs#L12)、[完整帧读取](../crates/fabric/src/session/read.rs#L310)。

同一 TCP 流上，已经写入半帧时不能插入另一帧；进入内核缓冲的数据也不能被后来控制帧超越。只修改队列优先级可以缩短尚未提交的数据等待，不能消除所有传输层阻塞。

应按以下顺序比较三种机制：

1. 保留单 TCP，在完整帧边界重新评估控制流，限制一次提交的帧数、字节和执行时间，减少未检查优先级的区间。
2. 一个逻辑 peer 下分开控制、交互调用与 bulk 的物理连接。参考 Pekko 与 NATS 的稳定映射，按顺序域分流；不能逐条按消息大小随机换连接。
3. 以 Quinn/QUIC 多 stream 对照丢包和 RTT 下的隔离效果，同时记录加密、协议处理、内存及 CPU。单机无丢包时不预设它优于 TCP。

这里的控制流包括传输信用、取消、退出和集群协调。业务上的 Task 状态查询即使 payload 很小，也不能自动获得无限控制优先级。Reply 可能很大，不能把所有 Reply 放入一个没有字节限制的高优先级连接。

连接拆分需要完整定义以下内容，才能成为可采用的方案：

- 顺序域与稳定映射。当前应用 FIFO 的范围发生变化时必须明确说明，不能只保证每条新连接内部有序。
- 逻辑 peer 的 generation、连接组代际与 lane 绑定。跨 lane Reply 仍需验证原 Ask 的归属，不能弱化当前 `(NodeId, route token)` 校验。
- 每类流量的条数、字节、执行槽及所有 lane 的总容量。增加连接不能直接按倍数增加总内存。
- 部分 lane 失效、取消先到、重复连接、替换与 drain。已发送而结果未知的请求不能因换连接被自动重发。
- 放置视图的可达性证明。控制连接存活不等于业务执行连接可达，不能据此错误满足 Resident 的接管条件。
- 新 wire 的握手、协议版本和整批升级要求。现有合同不支持混版本滚动，不能在实现中静默兼容。

## 请求状态与发送热路径

`AskTable` 将所有 peer 的请求放在一个 Mutex 下，登记时创建 oneshot 并维护 deadline heap。定时 sweep 不是逐次扫描全部请求，但 `fail_session` 会按 owner 筛选表，过多失效 heap 项还会触发重建。因此应分别计量正常登记/结算、过期、取消和 session 清理，不能只用一个平均 Ask/s 判断。[Ask 表](../crates/fabric/src/ask_table/mod.rs#L51)、[deadline 索引](../crates/fabric/src/ask_table/deadline.rs#L10)。

可比较固定数量分片、peer 本地请求表或有界 slot 加 generation 的索引。必须保留全进程 Ask 上限、旧 Reply 拒绝、截止时间不得提前触发的语义、取消后的槽位复用安全和 session 定向失败。无锁结构不是前提，减少竞争的所有权划分才是目标。

每次远端发送还要锁住 session map 取出 `Arc<Session>`，随后进入 session 的发送锁。候选重构是在成员或 session 变化时构建可用路由快照，让热路径读取快照中的目标句柄；旧快照仍可能存在，因此发送前的关闭、资格和代际校验不能删除。[session 查找](../crates/fabric/src/handle/delivery/node.rs#L93)、[发送队列](../crates/fabric/src/session/core.rs#L148)。

payload 已通过 `Bytes` 共享，编码仍会为固定 header 创建 buffer，Node destination 也有独立字节对象。只有分配剖析证明其显著时，才比较内联小 header、批量预留和复用缓冲。必须计入大 buffer 被小切片长期持有的内存，不能只统计逻辑 payload。[编码路径](../crates/fabric/src/codec/encode.rs#L55)。

## 广播、订阅与拓扑

`tell_topic` 已经只编码一次，再向 peer 队列投递共享帧。当前 Fabric 不追踪订阅兴趣，按节点能力进行扇出。Phoenix 的编码复用可以作为验证原则，但这一层无需重做相同优化。[topic 路径](../crates/fabric/src/handle/delivery/topic.rs#L6)。

进一步优化需要区分订阅分布。所有节点都有相同监听者时，兴趣路由不能减少投递；只有订阅稀疏时才可能减少跨节点流量。引入兴趣表还需要处理启动、动态订阅、重连和传播窗口，属于 Event 与 Fabric 的跨模块合同。

N=10 的 full mesh 只有 45 条节点间连接，数量本身不足以证明瓶颈。EMQX/Mria 减少的是同步复制参与者，Orleans 则仍复用节点间连接。中继、broker 或 core/replicant 角色会引入额外跳数和部署要求，在当前 32 节点边界内应先处理流量与执行成本。

## 验证矩阵

所有实验先固定总 CPU、runtime 线程、内存预算和成功结果，再比较方案。负载生成器、被测进程与存储的 CPU 分开报告。单机结论不外推为多机网络结果；跨宿主和真实网络分区未执行时记为 `UNKNOWN`。

| 场景 | 对照 | 必须记录与校验 |
| --- | --- | --- |
| 纯 dispatch 分布 | 现有选路与包含 dispatch 反馈的选择；N=1/2/4/8/10 | 每实例成功数、CPU、在途数、选路与拒绝；结果和 checksum 一致 |
| 单来源计算 | 直接 Tokio、Fabric 本机 Ask、单 peer 远端 dispatch；receiver 使用 1/2/4 个线程 | 同工作量的 CPU 秒、完成时间、实际并行度、其他短 Ask 的 p99 |
| 多生产者争用 | 单 peer 与多个 peer，固定总在途数 | Ask 表锁等待、session 查找、分配、吞吐与 p99；不能扩大 slots 获得假收益 |
| 混合消息 | 64B 短 Ask、1KiB 普通消息、64KiB bulk，单 TCP 与隔离连接 | 各类别排队、完整 RTT、Credit/Cancel/Departing 延迟、吞吐、队列字节与 RSS |
| 慢接收与部分故障 | 限速读、停止应用消费、断开指定连接、SIGSTOP、SIGKILL | 健康 peer 的延迟、全部 permit 回收、取消、Interrupted、重连和退出期限 |
| 传输选择 | 裸 TCP、当前 Fabric、修改后的 TCP；需要时加入 QUIC | 相同消息、窗口、持久语义及加密条件；RTT、丢包、CPU、系统调用与字节 |
| 广播与稀疏订阅 | 单发布者/全发布者、全节点/少量节点有监听者 | 独立事件数、实际回调数、编码次数、每节点网络字节、慢订阅者丢弃与内存 |
| 实际能力组合 | dispatch、Event、Resident、Livecell 转发与持久 Task 混合 | 各能力吞吐和尾延迟，Resident 顺序/归属，Task 租约与持久结果，不以总量掩盖退化 |

时间测量至少区分接纳、排队、写 socket、远端接纳、执行、完成和返回。时钟未同步时，只报告各进程内阶段时长与发起方 RTT，不相减两台机器的裸时间戳。统计固定工作量与持续负载，报告 p50/p95/p99，并单独列出失败、丢弃和未完成数量。

调试计数和 tracing 自身也会增加成本，应比较关闭和开启观测的开销。所有方案保留轻载和单生产者结果；提高饱和吞吐但显著拖慢短请求的方案不能凭总 QPS 宣称通过。

## 采用条件

先验证并修复 dispatch 的反馈缺口，再比较执行隔离、请求状态分片和路由快照。共享连接的重构以混合流量和慢接收端证据决定；若帧边界调度仍不能提供所需隔离，再评审多连接或 QUIC。

成熟系统的共同做法是明确工作所有权、减少重复处理、限制单次占用和传播背压。对 kxed，是否减少了真实链路成本需要上述实验回答。当前不能承诺一次协议替换彻底解决性能问题，也不能把存储、业务计算或压测端的限制计为 Fabric 的收益。
