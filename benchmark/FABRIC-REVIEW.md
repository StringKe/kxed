# Fabric 重构评估

Fabric 的 dispatch 已使用在途负载预占，Ask 在取得既有额度后由独立 Tokio task 执行，reader 在接收队列为空时直接分派接收帧。1 vCPU 测试机上，Fabric 单连接往返吞吐为裸 TCP 的 45% 至 71%，每条消息的固定 CPU 成本是跨进程路径的主要限制。共享连接上的流量竞争、全局请求表及发送热路径仍需独立定位；传输协议替换不能代替对这些成本的测量。

源码基线为 [AWS 验收记录](../docs/verification/2026-09-24-aws.md) 中的代码身份。dispatch 与执行隔离的实测见 [验收记录](../docs/verification/2026-09-27-aws-4ce8a5a.md#dispatch-计算与执行隔离)，通道对照见 [性能分析](ANALYSIS.md#通道对照)。外部实现与完整来源见 [架构对照](ARCHITECTURE.md)。下面区分已落地机制与候选改动，未测候选的收益为 `UNKNOWN`；wire 与部署拓扑仍遵守 [传输合同](../docs/FABRIC-TRANSPORT.md)。

## 定位与不可丢失的语义

业务仍使用一份代码、一个 binary 和同一套 API。增加进程只增加执行面，业务不选择 NodeId、连接或调度分片。Fabric 继续拥有成员、传输、放置视图和背压，Task 继续拥有持久任务语义，Resident 继续拥有实体状态与执行顺序。

必须保留本机短路、有界内存、取消、deadline、session 换代、退出回收、接纳与执行结果的区别，以及 `Interrupted` 的结果未知语义。Task 的持久接纳、租约、fencing 和至少一次执行不由 Fabric Ack 替代。

每对节点一个 TCP session 是现有实现及合同中的选型条件，不是同一业务 API 的必然要求。连接数、调度单位和内部数据结构可以重新评估。涉及 wire、顺序范围或部署拓扑的改变，需要在方案和实测证据齐备后确认。

## 已确认的结构与优先级

| 优先级 | 源码事实 | 对应影响 | 重构方向 |
| --- | --- | --- | --- |
| 执行放置 | dispatch 记录本机在途负载，并在选择目标时立即预占 | AWS N=10 计算为 N=1 的 9.299 倍，Tokio 均分对照为 9.769 倍；一轮中一台只完成 11 次 | 检查更多来源、异构 handler 与负载变化时的估计偏差 |
| 选路成本 | 轻量调用始终留在发起端，每次调用仍比较本机与全部 peer | 1 线程时 N=10 轻量 dispatch 为 N=1 的 0.449 倍，p50 从 51us 升到 300us | 先分别测量选路比较与成员维护的份额，再决定是否缓存选择结果 |
| 执行隔离 | consumer 并发等待准入额度，取得额度后才独立运行 Ask handler；reader 在队列为空时直接分派 | 4 线程时指定 peer 轻量 Ask 为本机 Ask 的 60%；1 vCPU 通道往返为裸 TCP 的 45% 至 71% | 减少短调用的调度成本，保留并行度、背压和回收 |
| 第二批 | control、Reply 和应用队列最终复用一个 socket；当前批次写完后才重新选择队列 | 新到的紧急帧无法越过已经进入当前写批次或内核发送缓冲的数据 | 完整帧边界调度、限制一次写入工作量；再比较独立连接 |
| 第二批 | peer 的应用流量共享 256 条信用，另有 byte budget；bulk 保留 32 条信用给其他流量 | 既有保护不能保证任意业务类别之间的公平，条数也不能代表字节或执行成本 | 联合测量按类别的信用、字节和执行槽；独立流预算需定义 wire 合同 |
| 第二批 | Ask 表按递增槽位键分成 16 个分片，各持一个 Mutex 与 deadline 索引；全进程容量由一个原子计数在登记前预占，单 peer 另有槽位配额；session 失效时逐分片按 owner 筛选 | 相邻请求落在不同分片，登记与结算不再竞争同一把锁；session 清理仍要依次锁住全部分片 | 分片后的锁等待与清理成本未单独测量；需要时再比较 peer 本地请求表 |
| 第二批 | 远端发送查找全局 session map 后还会进入 session 发送锁 | 多生产者存在重复同步与引用操作 | 在成员变更时发布可用路由快照，减少逐消息查找，保留代际与关闭校验 |
| 第三批 | topic 广播已编码一次并复用帧；writer 把批次拷贝进连续缓冲加密后一次写出，这是加密带来的一次拷贝；读侧在密文缓冲里原地解密，明文缓冲为空时直接把这条 record 切下来当明文，帧按 `Bytes` 切片交出，不再拷贝 | 写侧的一次拷贝来自加密；剩余成本可能在加密本身、头部分配、通知、上层解码和 fanout | 按分配次数、复制字节和唤醒次数定位后缩减实际重复工作 |
| 独立验证 | 本机 CPU、失效检测、重连、放置探测和业务传输共同影响集群稳定 | CPU 饱和或慢 peer 可能放大恢复与重连工作，当前贡献未知 | 混合负载下测本机调度延迟、误判和重连，不先扩大超时掩盖问题 |

优先级表示修复与实验的顺序，不表示已证明某项占据最多耗时。HTTP 在分机放置下与裸 Axum 同样接近线性扩容，持久 Task 的存储路径有独立等待；不能把整个系统的损失都归给 Fabric。

## 通用 dispatch 的调度闭环

基线的调用链为 `dispatch_route()` -> 按最小队列深度选节点（基线里的 `least_busy`，已被下文的预占表取代）-> 本机调用或远端 Ask。它按 `(queue_depth, NodeId)` 取最小值，而采样器只读取 TaskService 的 ready、running 和 remote running。纯 dispatch 没有改变该反馈，两进程实测每轮 512 次计算全部集中到同一节点。

当前 Runtime 使用固定容量的预占表和本机在途计数。选择目标和预占原子完成，相同估计负载优先本机。远端比较发布深度与该发送方在途数的较大值；本机使用 Task 采样深度加实时 dispatch 在途数。完成、取消和失败通过 RAII 释放；采样器把本机 dispatch 计入 `queue_depth`。[负载所有权](../crates/kxed/src/mailbox/dispatch_load.rs)、[调用入口](../crates/kxed/src/mailbox/dispatch/mod.rs)、[采样器](../crates/kxed/src/assembly/view.rs)。

Task adapter 已按远端快照深度加本机在途预留选择候选，因此这一结论不能套用到所有 Task。共享存储领取和亲和 HRW 也有各自的规则。[Task adapter](../crates/kxed/src/assembly/task_adapter/mod.rs) 的 `FabricTaskAdapter::select`。

这个估计不提供全局一致调度，也不推断 handler 的计算成本。P2C 是后续对照候选；当前至多 32 个节点，线性扫描的竞争成本需要测量。HRW 亲和和 Resident owner 保持各自的规则。

## 执行单位与故障隔离

基线的本机 worker 和远端 consumer 在各自的 `FuturesUnordered` 中直接 poll Ask handler。这个容器提供同一任务内的并发推进，不自动把 future 分配到独立线程。通用 dispatch 直接 await 业务函数，因此一个 consumer 的计算只能同时占用一个核心。

这一结构限定了来自同一个 consumer 的 CPU 并行度。Tokio 可以在不同次 poll 之间移动该任务，但不会同时在多个线程 poll 同一个任务。Erlang/OTP 的多个 runnable process、Orleans 的独立 activation 和 Seastar 的所有权分片，都提示执行单位应更接近业务独立性，不能只按网络来源划分。

当前 consumer 只并发等待准入。拿到全局 handler permit 和远端 session permit 后，由 Tokio 独立 task 执行业务；TaskTracker 与取消 token 保证关闭时析构 future。reader 解码出应用帧时，如果已交给 consumer 的帧全部处理完且没有暂停应用消费，就直接执行 Tell，或在两级额度都能立即取得时直接交给执行器；其余情况仍进入 consumer 队列，保留同一 session 的 Tell 顺序与 Ask 排队顺序。[直接分派](../crates/fabric/src/session/dispatch.rs)。

发起端的 `PendingAsk` 记录 receiver 是否已经得到结果。请求表总是先移除表项再结算，因此已得到结果的 Ask 在析构时跳过一次按 correlation 的表内取消，少取一次请求表锁。暂停应用消费时同样唤醒 consumer，使已挂在接收上的 consumer 重新读取暂停位。请求字节、信用与执行 permit 随调用持有，关闭等待 consumer 和执行任务全部结束。Tell 路由和 Resident 的同 key mailbox 不在本次并行化范围。[执行所有权](../crates/fabric/src/executor.rs)、[本机入口](../crates/fabric/src/handle/lifecycle/tasks.rs)、[远端入口](../crates/fabric/src/session/ask.rs)。

持久 Task 的远端 handler 仍由 Task runtime 拥有业务执行，外层 Fabric task 增加了一次调度，是否抵消其他收益需由 Task 回归测量确认。Event 按订阅者启动 runner，不走这条 Ask 执行路径。[Task 独立执行](../capabilities/task/src/service/remote.rs) 的 `run_isolated`、[Event runner](../capabilities/event/src/plugin.rs) 的 `EventPlugin::start`。

现有 Task 扩容基线每个实例使用一个 Tokio 线程，不能验证同一实例多线程下的上述差别。执行隔离对照必须加入单个 receiver 的多线程档位，并同时保留相同总 CPU 资源的比较。

## 连接与流量类别

Fabric 已有控制队列和 Reply 优先队列。writer 开始 `write_frames()` 后会把当前帧集加密成 record 并全部写出，结束后才回到优先级选择。`read_frame()` 也必须解出一帧全部字节才能解码。[writer](../crates/fabric/src/session/write/mod.rs) 的 `writer`、[record 层](../crates/fabric/src/session/secure/record.rs) 的 `RecordWriter::write_frames` 与 `RecordReader::read_frame`。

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

`AskTable` 把请求按递增槽位键的低位分到 16 个分片，每个分片一个 Mutex，各自维护 deadline 索引；登记时创建 oneshot。全进程 Ask 上限由一个原子计数在登记前预占、移出后归还，它同时是在途 gauge，单 peer 另有槽位配额。定时 sweep 与 `fail_session` 逐分片加锁收集过期项或按 owner 筛选，过多失效索引项仍会触发分片内重建。应分别计量正常登记/结算、过期、取消和 session 清理，不能只用一个平均 Ask/s 判断。[Ask 表](../crates/fabric/src/ask_table/mod.rs) 的 `AskTable`、[分片](../crates/fabric/src/ask_table/shards.rs) 的 `ShardedSlots`、[deadline 索引](../crates/fabric/src/ask_table/deadline.rs) 的 `DeadlineMap`。

分片保留了全进程 Ask 上限、旧 Reply 拒绝、截止时间不得提前触发、取消后的槽位复用安全和 session 定向失败。分片后的锁等待与 session 清理耗时没有单独测量；若 session 清理成为健康 peer 的延迟来源，再比较 peer 本地请求表。

每次远端发送还要锁住 session map 取出 `Arc<Session>`，随后进入 session 的发送锁。候选重构是在成员或 session 变化时构建可用路由快照，让热路径读取快照中的目标句柄；旧快照仍可能存在，因此发送前的关闭、资格和代际校验不能删除。[session 查找](../crates/fabric/src/handle/delivery/node.rs) 的 `FabricHandle::remote_session_for_kind`、[发送队列](../crates/fabric/src/session/core.rs) 的 `Session::enqueue_reserved`。

payload 已通过 `Bytes` 共享，编码仍会为固定 header 创建 buffer，Node destination 也有独立字节对象。只有分配剖析证明其显著时，才比较内联小 header、批量预留和复用缓冲。必须计入大 buffer 被小切片长期持有的内存，不能只统计逻辑 payload。[编码路径](../crates/fabric/src/codec/encode.rs) 的 `encode_envelope_wire`。

## 广播、订阅与拓扑

`tell_topic` 已经只编码一次，再向 peer 队列投递共享帧。当前 Fabric 不追踪订阅兴趣，按节点能力进行扇出。Phoenix 的编码复用可以作为验证原则，但这一层无需重做相同优化。[topic 路径](../crates/fabric/src/handle/delivery/topic.rs) 的 `FabricHandle::tell_topic`。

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

dispatch 反馈与执行隔离已有计算对照，轻量远端 Ask 的成本与多 peer 下轻量 dispatch 的退化仍需解决。请求状态分片和路由快照以同步成本测量决定；共享连接的重构以混合流量和慢接收端证据决定。若帧边界调度仍不能提供所需隔离，再评审多连接或 QUIC。

成熟系统的共同做法是明确工作所有权、减少重复处理、限制单次占用和传播背压。对 kxed，是否减少了真实链路成本需要上述实验回答。当前不能承诺一次协议替换彻底解决性能问题，也不能把存储、业务计算或压测端的限制计为 Fabric 的收益。
