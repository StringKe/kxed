# kxed 教程

每篇都从独立工程开始，前一篇的文件不必复制过来。准备 Rust 1.101.0 和 `curl`，个别章节还需要 `jq` 或其他工具。已有检出目录可以直接运行[示例工程](../../examples/README.md)。

## 快速上手

1. [第一个应用](01-start.md)从空目录启动 HTTP 服务。依次请求首页、`/healthz` 和 `/readyz`，应看到 `chat backend`、`ok`、`ready`。
2. [Procedure](02-procedures.md)用 REST 和 RPC 查询便签数量。两种调用都应返回 `1`，提交空文本应返回 `422`。

## 怎么读

**按已发布版本学习**。在仓库外按相对路径创建文件，用已安装版本对应标签的教程。保留服务终端，另开终端执行「验证」中的命令。切换项目前按 `Ctrl-C` 停止服务，释放端口。

**验证当前源码**。主分支可能已加入[未发布接口](../../CHANGELOG.md#unreleased)。仓库根目录执行下面的命令，替换为所需篇目。首次运行前应已按仓库锁文件取得依赖，可以运行 `cargo fetch --locked`。

```bash
cargo xtask guide-check --only docs/guide/02-procedures.md
```

命令在 `target/guide-check/` 重建独立工程，替换为仓库里的 `kxed`，继承根清单补丁并分配空闲端口。它会执行标记过的命令和测试，核对输出。手工运行生成的项目时，用文中的原端口。

## 按任务找教程

| 要做的事 | 教程 |
| --- | --- |
| 调整启动参数，检查部署环境 | [配置](03-config.md)、[运维命令](04-commands.md) |
| 存笔记、改表、查聊天记录 | [关系数据库](05-database.md)、[迁移与初始数据](06-migrations.md)、[全文检索](09-search.md) |
| 管理账号和登录态 | [认证与二次确认](07-auth.md)、[注册与登录](08-accounts.md) |
| 让工作在后台执行 | [任务队列](10-tasks.md)、[定时任务](11-cron.md)、[发布事件](12-events.md)、[站内信](13-notifications.md) |
| 让实例协作 | [有状态房间](14-residents.md)、[分发计算并等结果](15-dispatch.md)、[多实例集群](16-cluster.md) |
| 实时传输数据 | [流式导入、导出与订阅](17-procedure-streams.md)、[WebSocket 聊天室](24-websocket.md) |
| 直接处理 HTTP | [路由与测试](18-http.md)、[生成 URL 和协商缓存](19-http-advanced.md)、[文件上传与存储](20-files-storage.md) |
| 对接其他服务 | [分页、OpenAPI 与出站 HTTP](22-openapi-http-client.md)、[签名链接与 Webhook](23-signing-webhooks.md)、[TLS、HTTP/2 与 gRPC](25-tls-grpc.md) |
| 处理订单、余额及统计 | [状态机](26-state-machine.md)、[复式账本](27-ledger.md)、[Raft 共识](28-consensus.md)、[增量预聚合](30-rollups.md) |
| 检查接口是否变动 | [JSON 快照测试](29-snapshot-tests.md) |
| 构建页面 | [多语言、模板与缓存](21-i18n-templates.md)、[Vite 与 SPA 托管](31-frontend-vite.md)、[Fly 后台](../../crates/livecell/docs/FLY-GUIDE.md) |
| 把内部接口与主端口隔开 | [独立 JSON-RPC 监听](32-jsonrpc-listener.md) |
| 验证超时后实际保存的数据 | [事务回滚](33-transaction-timeout.md) |
| 从 Fly 提交数据中提取可写字段 | [表单与记录](34-fly-records.md) |

遇到错误先查[常见问题](troubleshooting.md)。查配置键、接口规则或部署方式，返回[文档首页](../README.md)。
