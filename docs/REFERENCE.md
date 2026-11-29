# 参考概览

本页是日常写业务代码与查配置参数时的总目录。无需按顺序通读，直接按手头用到的模块点进对应文档查函数签名、配置键或错误码即可。

初次接触 kxed 请先看 [运行模型](MODEL.md) 与 [上手教程](guide/README.md)；遇到陌生名词请查 [术语表](GLOSSARY.md)。

## 核心能力合同

| 模块 | 什么时候查它 | 文档入口 |
| --- | --- | --- |
| Procedure | 查 `#[query]` / `#[mutation]` / `#[subscription]` 宏参数、REST 路由映射、执行流水线与多语言客户端生成 | [Procedure 参考](PROCEDURE.md) |
| Task 与 Cron | 查后台任务重试退避、幂等去重、父子任务图（Map/MapReduce）、Cron 定时防重叠与死信重放 | [Task 合同](../crates/runtime/docs/TASK.md)、[Task 存储协议](../crates/runtime/docs/STORAGE.md) |
| Event | 查本机执行、全节点广播与 `durable` 持久化事件三种订阅方式，以及与数据库事务同提交的写法 | [Event 合同](../crates/runtime/docs/EVENT.md) |
| Resident | 查有状态单实例对象（如房间、计数器）的生命周期、一致性哈希选主、故障接管与 `fence` 防脑裂写法 | [Resident 合同](../crates/runtime/docs/RESIDENT.md) |
| Presence | 查 WebSocket 在线用户绑定、按用户 ID 定向 `push`、按房间主题 `broadcast` 与在线成员列表查询 | [Presence 合同](../crates/runtime/docs/PRESENCE.md) |

## 协议、配置与全局规格

| 主题 | 包含内容 | 文档入口 |
| --- | --- | --- |
| 常见业务配方 | 倒计时、整点开赛、Webhook 验签去重、实时排行榜、多端单点操作权与双人复核等现成方案 | [场景配方](COOKBOOK.md) |
| 原生 HTTP | `App::routes` 路由表、`AppErr` 错误构造、路由分组中间件、`AppCtx` 常用方法与 `TestApp` 测试断言 | [HTTP 参考](HTTP.md) |
| 原生 WebSocket | 原始 `Ws` 帧收发、`Socket::relay` 轻量透传频道、服务端订阅房间主题与连接保活 | [WebSocket 参考](WEBSOCKET.md) |
| 配置键总表 | 框架与插件全部配置键、默认值、`KXED__*` 环境变量规则、加密凭据文件与 `config check` 预检 | [配置参考](CONFIGURATION.md) |
| 自动审计字段 | `#[audit]` 宏自动维护的 9 个创建/修改/软删除字段，以及 `#[audit(history)]` 字段级变更历史 | [审计字段](AUDIT.md) |
| 容量与超时上限 | 连接数、队列内存、消息体积与优雅停机各阶段的固定上限及超限返回码 | [容量与期限上限](LIMITS.md) |
| 产品规格总合同 | 框架能力边界、`prelude` 导出清单、错误重试分类映射与进程完整生命周期定义 | [产品规格](SPEC.md) |

## 官方插件速查

所有插件的编译特性开关与配置段归属汇总在 [官方插件总表](../crates/plugins/docs/README.md)，按业务场景分类如下：

| 业务领域 | 官方插件入口 |
| --- | --- |
| 登录认证、权限与安全 | [认证与会话令牌](../crates/plugins/docs/AUTH.md)、[URL 路径授权](../crates/plugins/docs/AUTHZ.md)、[跨站防护与限流](../crates/plugins/docs/SECURITY.md)、[Cookie Session](../crates/plugins/docs/SESSION.md) |
| 数据库、缓存与文件存储 | [SeaORM 数据库](../crates/plugins/docs/SEAORM.md)、[Redis 连接池](../crates/plugins/docs/REDIS.md)、[统一缓存与分布式锁](../crates/plugins/docs/CACHE.md)、[S3 / 本地对象存储](../crates/plugins/docs/OBJECT-STORE.md)、[全文检索与聚合分析](../crates/plugins/docs/SEARCH.md) |
| 领域引擎与共识 | [持久化状态机](../crates/plugins/docs/STATE-MACHINE.md)、[复式账本](../crates/plugins/docs/LEDGER.md)、[Raft 复制状态机与共识](../crates/plugins/docs/CONSENSUS.md) |
| 多端 SDK 与协议桥接 | [OpenAPI 3.1 文档](../crates/plugins/docs/OPENAPI.md)、[TypeScript 客户端](../crates/plugins/docs/RPC-TS.md)、[Java 客户端](../crates/plugins/docs/RPC-JAVA.md)、[PHP 客户端](../crates/plugins/docs/RPC-PHP.md)、[gRPC 桥接](../crates/plugins/docs/RPC-GRPC.md)、[MCP 桥接](../crates/plugins/docs/RPC-MCP.md)、[出站 HTTP 客户端](../crates/plugins/docs/HTTP-CLIENT.md) |
| 消息通知与多端互斥 | [站内信与多渠道通知](../crates/plugins/docs/NOTIFY.md)、[断线续传可靠推送](../crates/plugins/docs/RELIABLE-PUSH.md)、[单账号多设备租约](../crates/plugins/docs/DEVICE-LEASE.md) |
| 模板渲染、国际化与工具 | [HTML 与邮件模板](../crates/plugins/docs/TEMPLATES.md)、[Fluent 多语言](../crates/plugins/docs/I18N.md)、[离线 IP 归属地查询](../crates/plugins/docs/IP.md)、[可验证公平随机抽取](../crates/plugins/docs/DRAW.md) |
| 动态开关、调试与扩展 | [后台动态设置](../crates/plugins/docs/SETTINGS.md)、[灰度功能开关](../crates/plugins/docs/FEATURES.md)、[近期请求与慢 SQL 面板](../crates/plugins/docs/INSPECT.md)、[集成测试客户端](../crates/kxed/src/testing/README.md)、[编写自定义插件](../crates/core/docs/PLUGIN.md) |

## 服务端驱动界面（Livecell / SDUI / Fly）

用纯 Rust 在服务端编写实时交互界面分为三层，按项目需求选择：

| 使用场景 | 推荐层级与阅读顺序 |
| --- | --- |
| 快速搭建多租户 CRUD 管理后台与数据看板 | 先跟 [Fly 实战教程](../crates/livecell/docs/FLY-GUIDE.md) 跑通，再查 [Fly 应用层合同](../crates/livecell/docs/FLY.md) 与 [Fly 设计规范](../crates/livecell/docs/FLY-DESIGN.md) |
| 使用现成表单、表格、弹窗组件或封装自定义业务组件 | 查阅 [SDUI 组件库参考](../crates/livecell/docs/SDUI.md) 与 [自定义组件扩展指南](../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| 直接控制底层 HTML 局部更新（morph）、页面生命周期与跨节点状态恢复 | 查阅 [Livecell 运行时合同](../crates/livecell/docs/LIVECELL.md) |
