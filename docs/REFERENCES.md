# 参考

本文件是设计取舍引用的外部系统、论文与实现，按 kxed 内部机制的主题分组。它不是产品合同，也不是 `docs/` 的索引；文档索引在 [`../README.md`](../README.md) 的「产品文档」一节。

## 成员 gossip

- chitchat（Quickwit）：https://github.com/quickwit-oss/chitchat
- ALGORITHM.md：https://github.com/quickwit-oss/chitchat/blob/main/ALGORITHM.md
- Scuttlebutt：https://www.cs.cornell.edu/home/rvr/papers/flowgossip.pdf
- Phi-accrual：https://www.researchgate.net/publication/29682135_The_ph_accrual_failure_detector
- docs.rs ChitchatConfig：https://docs.rs/chitchat/latest/chitchat/struct.ChitchatConfig.html

这些资料只用于解释内部机制的取舍，不定义另一套产品模型。`kxed` facade 的 `App::new()` 使用私有默认 assembly，各 capability 和 Plugin package 仍可直接组合；Gateway 只是可选部署入口。

## 实时与 Presence

- Phoenix Presence：https://github.com/phoenixframework/phoenix/blob/main/guides/real_time/presence.md
- Phoenix.PubSub：https://hexdocs.pm/phoenix_pubsub/Phoenix.PubSub.html
- PG2 adapter 源码：https://github.com/phoenixframework/phoenix_pubsub/blob/master/lib/phoenix/pubsub/pg2.ex
- Phoenix.Tracker：https://hexdocs.pm/phoenix_pubsub/Phoenix.Tracker.html
- Channel 指南：https://github.com/phoenixframework/phoenix/blob/v1.6.15/guides/real_time/channels.md

## 触发不等于执行、格子而非选主

- Oban Cron：https://hexdocs.pm/oban/periodic_jobs.html
- Horde：https://github.com/elixir-horde/horde
- Quantum run_strategy：https://hexdocs.pm/quantum/configuration.html
- Pekko Sharding：https://pekko.apache.org/docs/pekko/2.0/typed/cluster-sharding-concepts.html
- Akka Sharded Daemon Process：https://doc.akka.io/docs/akka/current/typed/cluster-sharded-daemon-process.html
- Akka Cluster Singleton（官方劝退当默认）：https://doc.akka.io/docs/akka/current/cluster-singleton.html
- Akka 集群综述：https://akka.io/blog/how-does-akka-clustering-work

`kxed-resident` 与显式内存 Cron 使用 HRW 在放置视图上计算归属，不选全局 leader，`fabric.placement.quorum` 成立时该视图才有效。Resident 接管前要对全部前任发起 `KIND_RESIDENT_RELEASE` 握手拿到明确清除，或等到租约过期；只有从未观察到远端成员且 `fabric.seeds` 为空，或视图稳定超过一个覆盖探针 TTL、推送间隔、租约 tick 与一个 fence 秒的 takeover window，才跳过握手。完整合同见 [`RESIDENT.md`](RESIDENT.md) 第 6 节。默认持久 Task 与 Cron 通过共享存储的租约和事务协调，见 [Task 存储协议](../capabilities/task/STORAGE.md)。

## 身份寻址（对照「不标就本地」）

- Orleans 总览：https://learn.microsoft.com/en-us/dotnet/orleans/overview
- Orleans 官网：https://dotnet.github.io/orleans/
- Orleans 与 ASP.NET 同进程：https://learn.microsoft.com/en-us/dotnet/orleans/host/client
- Orleans 论文：https://www.microsoft.com/en-us/research/publication/orleans-distributed-virtual-actors-for-programmability-and-scalability/
- Durable Objects：https://developers.cloudflare.com/durable-objects/concepts/what-are-durable-objects/
- Durable Objects WebSocket：https://developers.cloudflare.com/durable-objects/best-practices/websockets/

## 传输适配器与 EventBus

- Vert.x Core / Clustered Event Bus：https://vertx.io/docs/4.5.32/vertx-core/java
- Vert.x EventBus API：https://vertx.io/docs/apidocs/io/vertx/core/eventbus/EventBus.html

## 入口（可选，不当 Bus）

- Gateway API：https://gateway-api.sigs.k8s.io/
- Envoy Gateway：https://github.com/envoyproxy/gateway
- gateway-api-rs：https://github.com/kube-rs/gateway-api-rs

## Fabric 形状

- RSocket 交互模型（tell / ask / REQUEST_N）
- Akka Artery：一对节点一条连接 + 批 flush
- Erlang distribution：同节点零编码；mailbox 无界不抄
- BEAM scheduler：https://blog.appsignal.com/2024/04/23/deep-diving-into-the-erlang-scheduler.html
- OTP distributed applications（对照：整份应用 failover 到备用节点，和 kxed 逐条 schedule/entity 用 HRW 独立选 owner 的格子路数相反）：https://github.com/erlang/otp/blob/master/system/doc/design_principles/distributed_applications.md
- SD Erlang 规模上限：https://arxiv.org/abs/1704.07234

## Rust 零件（整机没有）

- Coerce：https://github.com/LeonHartley/Coerce-rs
- ractor / ractor_cluster：https://github.com/slawlor/ractor
- Kameo：https://github.com/tqwewe/kameo
- Murmer：https://lib.rs/crates/murmer
- Cruster（entity + singleton cron，和分格相反）：https://github.com/Effectful-Tech/cruster
