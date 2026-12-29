# 示例

从 [hello](hello/README.md) 验证本机工具链。其余示例按目标选一个运行即可。以下命令取得源码。已经有仓库时直接进入仓库根目录。

```bash
git clone https://github.com/StringKe/kxed.git
cd kxed
```

## 选择入口

| 想验证什么 | 建议顺序 |
| --- | --- |
| 第一个 API 与调用方 | [HTTP](hello/README.md) -> [请求与上传](http-features/README.md) -> [生成客户端](rpc-clients/README.md) |
| 同一份数据怎样被多人处理 | [任务队列](task-queues/README.md) -> [跨节点投递](procedure-cluster/README.md) -> [完整后端](full-backend/README.md) |
| 管理后台怎样与服务端交互 | [字段与列表](livecell-foundation/README.md) -> [店铺后台](full-admin/README.md) -> [多租户授权](fly-tenant/README.md) |
| 前端如何接入 | [Vite 单页](web-spa/README.md) · [Solid SSR 与 PWA](../crates/kxed/examples/web-ssr-solid/README.md) · [小游戏沙箱](minigame-sandbox/README.md) · [客户端选型](../clients/README.md) |
| 其他能力 | [协议](#api-与协议) · [多实例](#后台任务与多实例) · [搜索与账本](#搜索与领域数据) · [外部集成](#外部集成与插件开发) · [Web 与后台](#web-与管理后台) |

## 运行与复验

- **独立工程** 下表中 `examples/` 下的 Rust 工程通过 `cargo run --locked -p kxed-example-<目录名>` 选择。先看各自的启动步骤，部分工程还需创建数据库、设置密钥或启动第二个进程。`minigame-sandbox` 使用 npm。
- **主包示例** [nsh-ssr](../crates/kxed/examples/nsh-ssr/README.md)、[web-ssr-solid](../crates/kxed/examples/web-ssr-solid/README.md) 与 [ssr-render](../crates/kxed/examples/ssr-render/README.md) 在 `crates/kxed/examples/`。按各自说明先构建前端。手记使用 `cargo run --locked -p kxed --features nsh-ssr --example nsh-ssr`，Solid 使用 `cargo run --locked -p kxed --features web-ssr --example web-ssr-solid`，渲染库使用 `cargo run --locked -p kxed --features web-ssr --example ssr-render`。
- **核对结果** 在仓库根目录执行命令。服务就绪后另开终端验证，命令依赖启动时的环境变量或进程号时按各页说明使用同一终端。除多节点示例外，占用同一端口的服务分开运行。结束后在启动终端按 Ctrl+C，后台进程按示例记录的 PID 停止。
- **隔离数据** 为示例使用独立的数据库、缓存命名空间和测试账户。尤其注意 [full-admin](full-admin/README.md) 启动时会重建店铺数据。重试前先确认示例是保留数据、按需初始化还是每次重置。

## API 与协议

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [hello](hello/README.md) | 启动第一个 HTTP 服务 | 8080 |
| [http-features](http-features/README.md) | 验证 SSE、上传与模板渲染 | 8080 |
| [rpc-clients](rpc-clients/README.md) | 生成客户端并对照 REST 与 RPC 响应 | 8080 |
| [mcp](mcp/README.md) | 通过 MCP 查询自己的订单 | 8080 |
| [oauth-provider](oauth-provider/README.md) | 运行 OAuth 2.1、OIDC 与 Device Code 授权服务端 | 8080 |
| [identity-staff-oidc](identity-staff-oidc/README.md) | 单应用接入员工统一身份、Fly 后台、Passkey、OIDC 与受限 MCP | 8080 |
| [identity-c-multi-region](identity-c-multi-region/README.md) | 多市场 C 端双 Realm 独立 Cookie、OTP、OAuth、游客转正与注销恢复 | 8080 |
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
| [livecell-foundation](livecell-foundation/README.md) | 验证 Livecell 页面切换、弹窗联动、表格和上传 | 18082 |
| [livecell-custom-field](livecell-custom-field/README.md) | 给表单增加星级评分 | 18081 |
| [livecell-cluster](livecell-cluster/README.md) | 让 Livecell 页面跨节点恢复 | 18181、18182 |
| [fly-tenant](fly-tenant/README.md) | 在 Fly 后台验证租户隔离 | 8080 |
| [full-admin](full-admin/README.md) | 管理店铺商品与订单 | 18083 |
| [web-ssr-solid](../crates/kxed/examples/web-ssr-solid/README.md) | 对照 SSR 首屏、浏览器接管、PWA 和纯客户端路由 | 8080 |
| [nsh-ssr](../crates/kxed/examples/nsh-ssr/README.md) | 在浏览器接管前查看服务端渲染的手记 | 8080 |

## 完整后端

| 示例 | 任务 | 端口 |
| --- | --- | --- |
| [full-backend](full-backend/README.md) | 运行多协议业务后端 | 8080、TCP 9443、UDP 9444 |

连接外部数据库或 Redis 时，先看[本地测试服务](../CONTRIBUTING.md#本地测试服务)。要从头编写同类功能，见[教程](../docs/guide/README.md)。
