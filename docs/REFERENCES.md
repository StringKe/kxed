# 外部参考

本文按设计主题列出官方文档、论文与实现来源。kxed 的行为由 [产品规格](SPEC.md) 和专题合同定义，外部系统的能力不构成 kxed 的兼容承诺。仓库文档入口见 [文档索引](README.md)。

## SDUI 与应用开发

| 来源 | 对应主题 |
| --- | --- |
| [Livewire wire:model](https://livewire.laravel.com/docs/4.x/wire-model) | 字段同步、事件触发与更新时机 |
| [Livewire actions](https://livewire.laravel.com/docs/4.x/actions) | 浏览器动作与服务端调用 |
| [Flux UI sidebar](https://fluxui.dev/blog/2025-09-03-collapsible-sidebars)、[callout](https://fluxui.dev/components/callout) | SDUI 的通用组件组合、语义布局与定制边界 |
| [Filament Resource](https://filamentphp.com/docs/5.x/resources/overview) | 资源、页面与 CRUD 的应用组织 |
| [Filament nested resources](https://filamentphp.com/docs/5.x/resources/nesting) | 父资源与子资源路由 |
| [Filament tenancy](https://filamentphp.com/docs/5.x/users/tenancy) | 资源归属与租户上下文 |
| [Mantine](https://mantine.dev/)、[Mantine colors](https://mantine.dev/theming/colors/) | SDUI 组件的视觉：颜色、阴影、圆角与主题配色，以及 Card、Badge、Indicator、SemiCircleProgress 等组件的形态与命名 |
| [Ant Design docs/spec](https://github.com/ant-design/ant-design/tree/230af2a36430609a5164569522bfd0065dd0c059/docs/spec) | Fly 后台的布局、动效、字号与交互规范，完整主题映射见 [Fly 设计规范](FLY-DESIGN.md) |

kxed 对应合同分别是 [Livecell runtime](LIVECELL.md)、[SDUI](SDUI.md) 和 [Fly](FLY.md)。Rust 显式契约、同步 render、service 数据操作和普通 CSS 是本项目的实现边界。

## 业务认证

| 来源 | 对应主题 |
| --- | --- |
| [Sa-Token 会话模型](https://github.com/dromara/sa-token/blob/dev/sa-token-doc/fun/session-model.md) | 账户、设备与 token 的服务端会话管理 |
| [Laravel authentication](https://laravel.com/docs/13.x/authentication) | session ID 轮换、登出与凭据失效 |
| [Laravel Sanctum](https://laravel.com/docs/13.x/sanctum) | 只保存摘要的 API token、abilities 与服务端撤销 |

kxed 的状态归属、共享存储和撤销边界见 [认证合同](AUTH.md)。

## 任务与周期调度

| 来源 | 对应主题 |
| --- | --- |
| [PowerJob MapReduceProcessor](https://github.com/PowerJob/PowerJob/blob/master/powerjob-worker/src/main/java/tech/powerjob/worker/core/processor/sdk/MapReduceProcessor.java) | Map 子任务与结果汇集接口 |
| [Oban periodic jobs](https://hexdocs.pm/oban/periodic_jobs.html) | 周期计划与任务执行的区分 |
| [Quantum configuration](https://hexdocs.pm/quantum/configuration.html) | 调度与运行策略 |

kxed 的持久接纳、租约、Cron occurrence 与图恢复以 [Task 存储协议](../capabilities/task/STORAGE.md) 为准。

## 成员与故障检测

- [Chitchat](https://github.com/quickwit-oss/chitchat) 与 [算法说明](https://github.com/quickwit-oss/chitchat/blob/main/ALGORITHM.md)。
- [Scuttlebutt 论文](https://www.cs.cornell.edu/home/rvr/papers/flowgossip.pdf)。
- [Phi-accrual failure detector 论文](https://www.researchgate.net/publication/29682135_The_ph_accrual_failure_detector)。

成员、传输与放置在 kxed 中具有不同职责，见 [Fabric transport](FABRIC-TRANSPORT.md)。

## 有状态实体与连接通知

- [Orleans 概览](https://learn.microsoft.com/en-us/dotnet/orleans/overview) 与 [论文](https://www.microsoft.com/en-us/research/publication/orleans-distributed-virtual-actors-for-programmability-and-scalability/)。
- [Pekko cluster sharding](https://pekko.apache.org/docs/pekko/2.0/typed/cluster-sharding-concepts.html)。
- [Akka Sharded Daemon Process](https://doc.akka.io/docs/akka/current/typed/cluster-sharded-daemon-process.html) 与 [Cluster Singleton](https://doc.akka.io/docs/akka/current/cluster-singleton.html)。
- [Horde](https://github.com/elixir-horde/horde)。
- [Cloudflare Durable Objects](https://developers.cloudflare.com/durable-objects/concepts/what-are-durable-objects/)。
- [Phoenix Presence](https://github.com/phoenixframework/phoenix/blob/main/guides/real_time/presence.md)、[PubSub](https://hexdocs.pm/phoenix_pubsub/Phoenix.PubSub.html) 与 [Tracker](https://hexdocs.pm/phoenix_pubsub/Phoenix.Tracker.html)。

kxed 的实体唯一归属、接管与 fence 由 [Resident 合同](RESIDENT.md) 定义。Presence 只处理连接位置与通知。

## 内部传输与部署入口

- [Vert.x EventBus API](https://vertx.io/docs/apidocs/io/vertx/core/eventbus/EventBus.html)。
- [Erlang distributed applications](https://github.com/erlang/otp/blob/master/system/doc/design_principles/distributed_applications.md)。
- [Scalable Distributed Erlang 论文](https://arxiv.org/abs/1704.07234)。
- [Kubernetes Gateway API](https://gateway-api.sigs.k8s.io/) 与 [Envoy Gateway](https://github.com/envoyproxy/gateway)。

部署入口不替代框架内部 Fabric。操作说明见 [部署指南](../deploy/README.md)。

## Rust 实现参考

[Coerce](https://github.com/LeonHartley/Coerce-rs)、[ractor](https://github.com/slawlor/ractor) 与 [Kameo](https://github.com/tqwewe/kameo) 用于比较 actor 实现方式。这份列表不是 Cargo 依赖清单，实际依赖以 workspace manifest 和 Cargo.lock 为准。

官方文档检索使用 Context7，GitHub 实现检索使用 gh_grep。引用链接直接指向原始来源；版本、API 与支持范围需要在采用时重新核对。
