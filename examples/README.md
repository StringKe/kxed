# 示例

按想验证的功能选择工程。示例详情有启动命令、前置条件和预期结果。首次在本地运行前，先克隆仓库并进入根目录。

```bash
git clone https://github.com/StringKe/kxed.git
cd kxed
```

## API 与协议

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [启动最小 HTTP 服务](hello/README.md) | 零配置启动路由，查看 `/healthz` 和 `/readyz` 的响应 | 8080 |
| [搭建支持上传与事件流的 HTTP 服务](http-features/README.md) | 试用 SSE 广播、流式文件上传、静态资源、TLS、多语言和服务端模板 | 8080 |
| [用同一契约提供 API 和客户端](rpc-clients/README.md) | 同一业务函数开放 REST 和 RPC，生成 OpenAPI 以及 TypeScript、Java、PHP 客户端 | 8080 |
| [把业务查询提供给 MCP 客户端](mcp/README.md) | 在 REST、RPC 和 MCP 上调用同一个使用 JWT 认证的查询 | 8080 |
| [在同一端口提供 HTTP 和 gRPC](grpc/README.md) | 用自有 `.proto` 提供 gRPC 服务，与 HTTP 路由共享应用上下文 | 8080 |
| [为业务 TCP 定义分帧规则](custom-tcp-framer/README.md) | 按行收发数据，限制单帧大小，并观察连接与停机行为 | 8080、TCP 9443 |

## 后台任务与多实例

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [隔离扣款队列与报表队列](task-queues/README.md) | 配置优先级、并发上限和定时任务，检查积压并重放死信 | 8080 |
| [把实时报价派发到计算节点](result-dispatch/README.md) | 网关接收跨进程计算结果，按业务错误或暂时故障分别处理 | 8080、8081 |
| [让两个实例接管后台任务](procedure-cluster/README.md) | 停掉正在处理任务的实例，观察存活实例在租约到期后接管并完成任务 | 8080、8081 |
| [把有状态计数器安全写入 SQL](resident-sql/README.md) | 接管计数器后阻止旧实例迟到写入，观察数据库中断时的响应 | 8080 |

## 搜索与领域数据

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [为文章库增加全文搜索](search/README.md) | 从事务 outbox 同步索引，在 SQL 中查询权威数据，切换检索引擎 | 8080 |
| [运行三节点复式账本](consensus-ledger/README.md) | 提交批量转账、按线性一致语义读取余额，并验证切主与快照恢复 | 8080 |

## 外部集成与插件开发

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [实现有依赖的自定义插件](plugin-lifecycle/README.md) | 按依赖顺序启动插件，管理有界工作池并按反向依赖顺序停机 | 8080 |
| [给笔记服务接入数据库与权限](plugin-stack/README.md) | 组合官方插件，实现 RBAC、审计、乐观锁和按账户限流导出 | 18080 |
| [可靠投递发货 Webhook](webhook/README.md) | 发送带时间戳签名的回调，按响应状态重试或转入死信 | 8080、订阅方 9000 |
| [发送订单邮件](mailer/README.md) | 对照持久事件订阅、带死信任务和自定义通知通道三种投递方式 | 8080、Mailpit 2525 和 8025 |

## Web 与管理后台

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [构建 Vite 前端并同源托管](web-spa/README.md) | 从开发代理调用后端，验证 Cookie 会话和实时订阅，再把 SPA 随后端发布 | 5173（开发）、8080（生产） |
| [体验 Livecell 表单与同步](livecell-foundation/README.md) | 操作实时校验表单、URL 同步表格、树形拖拽、图表和编辑器 | 18082 |
| [实现自定义星级评分控件](livecell-custom-field/README.md) | 给表单扩展自定义控件，复用字段标签、校验提示和无障碍属性 | 18081 |
| [让界面状态跨实例恢复](livecell-cluster/README.md) | 检查页面状态转发、跨节点广播和共享上传锁，验证归属节点断连后的重挂 | 18181、18182 |
| [搭建多租户订单协作后台](fly-tenant/README.md) | 操作订单履约，验证租户及创建人权限隔离，查看实时发货通知 | 8080 |
| [搭建电商运营后台](full-admin/README.md) | 管理商品、库存、订单和优惠券，查看经营图表并切换后台布局 | 18083 |

## 完整后端与官网

| 示例 | 可以验证什么 | 端口 |
| --- | --- | --- |
| [运行完整业务后端](full-backend/README.md) | 在同一进程运行 HTTP、WebSocket、TCP、UDP、后台任务和有状态房间，也是部署模板的参考工程 | 8080、TCP 9443、UDP 9444 |
| [运行 kxed 官网与文档站](site/README.md) | 用 Livecell 和 SDUI 渲染文档、全文搜索、可缓存的匿名首屏和交互演示 | 18084 |

## 本地运行前提

- **数据库与缓存**。多数示例用进程内数据或本地 SQLite 启动。[完整后端](full-backend/README.md)、[插件组合](plugin-stack/README.md)、[SQL 计数器](resident-sql/README.md) 和 [全文搜索](search/README.md) 的外部服务选项见各工程说明。[本地测试服务](../CONTRIBUTING.md#本地测试服务)
- **邮件**。订单邮件示例的自动化测试自带模拟 SMTP 服务，手工体验时用 Mailpit 查看收到的邮件。[运行订单邮件示例](mailer/README.md)
- **多实例**。本机启动多个实例时，为它们分配独立监听地址并按选定方式配置发现。[任务接管示例](procedure-cluster/README.md) · [Livecell 多实例示例](livecell-cluster/README.md)
- **配置**。仓库示例能定位随工程提供的配置。业务工程的配置读取方式见 [配置教程](../docs/guide/03-config.md)。
