# 示例

首次运行从 [hello](hello/README.md) 开始。在仓库根目录执行各示例的命令，等服务就绪后另开终端验证。端口相同的示例请分开运行。

```bash
git clone https://github.com/StringKe/kxed.git
cd kxed
```

## API 与协议

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [hello](hello/README.md) | 启动第一个 HTTP 服务 | 8080 |
| [http-features](http-features/README.md) | 验证 SSE、上传与模板渲染 | 8080 |
| [rpc-clients](rpc-clients/README.md) | 生成客户端并对照 REST 与 RPC 响应 | 8080 |
| [mcp](mcp/README.md) | 通过 MCP 查询自己的订单 | 8080 |
| [oauth-provider](oauth-provider/README.md) | 运行 OAuth 2.1、OIDC 与 Device Code 授权服务端 | 8080 |
| [grpc](grpc/README.md) | 在同一端口调用 HTTP 和 gRPC | 8080 |
| [custom-tcp-framer](custom-tcp-framer/README.md) | 用换行符分隔 TCP 消息 | 8080、TCP 9443 |

## 后台任务与多实例

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [task-queues](task-queues/README.md) | 重试失败的扣款任务 | 8080 |
| [result-dispatch](result-dispatch/README.md) | 把报价请求交给计算节点 | 8080、8081 |
| [procedure-cluster](procedure-cluster/README.md) | 跨节点提交和查询任务 | 8080、8081 |
| [resident-sql](resident-sql/README.md) | 把房间计数器保存到 SQL | 8080 |

## 搜索与领域数据

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [search](search/README.md) | 同步文章索引并执行全文检索 | 8080 |
| [consensus-ledger](consensus-ledger/README.md) | 验证批量转账的原子性 | 8080 |

## 外部集成与插件开发

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [plugin-lifecycle](plugin-lifecycle/README.md) | 验证插件启动、限流与停机顺序 | 8080 |
| [plugin-stack](plugin-stack/README.md) | 给笔记服务接入数据库与审计 | 18080 |
| [webhook](webhook/README.md) | 接收带签名的发货 Webhook | 8080、订阅方 9000 |
| [mailer](mailer/README.md) | 向测试邮箱投递订单邮件 | 8080、Mailpit 2525 和 8025 |

## Web 与管理后台

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [web-spa](web-spa/README.md) | 开发和发布 Vite 单页应用 | 5173（开发）、8080（生产） |
| [minigame-sandbox](minigame-sandbox/README.md) | 跨源联调 PixiJS 8 小游戏与宿主沙箱协议 | 4173（宿主）、4174（游戏） |
| [livecell-foundation](livecell-foundation/README.md) | 验证 Livecell 的通知与页面切换 | 18082 |
| [livecell-custom-field](livecell-custom-field/README.md) | 给表单增加星级评分 | 18081 |
| [livecell-cluster](livecell-cluster/README.md) | 让 Livecell 页面跨节点恢复 | 18181、18182 |
| [fly-tenant](fly-tenant/README.md) | 在 Fly 后台验证租户隔离 | 8080 |
| [full-admin](full-admin/README.md) | 管理店铺商品与订单 | 18083 |
| [nsh-ssr](../crates/kxed/examples/nsh-ssr/README.md) | 在浏览器接管前查看服务端渲染的手记 | 8080 |

## 完整后端

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [full-backend](full-backend/README.md) | 运行多协议业务后端 | 8080、TCP 9443、UDP 9444 |

连接外部数据库或 Redis 时，先看[本地测试服务](../CONTRIBUTING.md#本地测试服务)。要从头编写同类功能，见[教程](../docs/guide/README.md)。
