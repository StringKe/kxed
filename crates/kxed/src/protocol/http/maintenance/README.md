# 维护模式（Maintenance Mode）

维护模式用于版本发布、数据迁移或线上排障期间临时拦截外部业务流量：开启后业务 HTTP 路由与新 WebSocket 握手统一返回 503（带 `Retry-After`），而健康探针、指标采集与后台任务保持正常运行。所有 `kxed` 应用二进制均内置 `./app down` 与 `./app up` 运维子命令，代码侧接口位于 `kxed::maintenance`。

## 快速上手（CLI 命令）

```bash
./app down --force --retry 60 --secret --message "Back at 14:00"
./app down --force --secret-stdin < maintenance-secret.txt
./app up
```

| 参数 | 作用 |
| --- | --- |
| `--retry <SECS>` | 设置 503 响应头 `Retry-After` 的秒数，默认 `60` |
| `--secret` | 自动生成 64 位十六进制随机放行口令，在终端输出一次免拦截访问路径 `bypass` |
| `--secret-stdin` | 从终端无回显输入或 stdin 首行读取自定义口令（32..=128 位字母、数字、`-`、`_`，不经命令行参数传递防审计日志泄露） |
| `--message <TEXT>` | 自定义 503 响应中的提示文案（默认 `the service is down for maintenance`） |

- `down` 属于破坏性命令，非交互环境须传 `--force`；重复执行 `down` 会覆盖上一次设置，执行 `up` 立即恢复对外服务。
- **内部绕过验证**：运维人员在浏览器打开 `/_kxed/maintenance/<SECRET>` 后会写入会话级 `kxed_maintenance` Cookie（配置 `app.name`/`app.slug` 时自动命名为 `<slug>_maintenance`）并 302 跳回 `/`，此后该浏览器可正常访问业务页面；放行入口只存 blake3 哈希且按客户端 `ClientIp` 严格限流（单来源每分钟试错满 10 次回 429 `rate_limited`，单进程每分钟最多追踪 1000 个试错来源）。

## 响应格式与拦截范围

默认返回 503 JSON 错误响应：

```json
{"error":"maintenance","message":"Back at 14:00"}
```

需要向浏览器展示自定义 HTML 维护页时，在启动时注册一次 `App::maintenance_page`（状态码与 `Retry-After` 由框架强制设为 503）：

```rust
App::new().maintenance_page(|message: Option<&str>| {
    Html(format!("<h1>{}</h1>", message.unwrap_or("Down for maintenance")))
})
```

| 流量与组件类别 | 维护期间行为 |
| --- | --- |
| 业务 HTTP 路由、静态文件挂载、未匹配路径、新 WebSocket 握手 | 拦截并返回 503（位于认证与安全中间件最外层） |
| 已建立的存量 WebSocket 连接 | 保持不断开 |
| `/healthz`、`/readyz`、`/metrics` 及独立运维端口 | 正常返回 200，不触发容器编排重启或摘流 |
| 后台 Task、Cron 调度、原生业务 TCP / UDP | 正常继续运行 |

## 状态来源与多进程

程序内可通过 `ctx.tasks()?.maintenance()` 与 `set_maintenance(..)` 读写 `Maintenance` 状态（支持 `Maintenance::generate_bypass_secret()`）。状态存储按应用配置自动选路：

1. **共享 Task 存储（优先）**：存入 Task 控制行，各节点按 `tasks.storage.poll_interval`（默认 100ms）极速同步，任一处执行 `down` 即覆盖全集群（命令输出 `scope: shared`）。
2. **业务 SQL 数据库（次选）**：未开启 Task 存储但配置了非内存 SQL `database.url` 时，自动在业务库创建单表 `kxed_task_control` 并每秒同步全集群。
3. **工作目录本地文件（兜底）**：纯无状态单机应用写入 `kxed-maintenance` 文件并每秒轮询（`scope: local`）；若配置声明了多进程集群（如 `fabric.seeds` 非空）或显式使用进程内内存 Task 存储，`down` 与 `up` 会以退出码 69 拒绝执行，防止只切单机导致集群状态分裂。

服务进程启动时会等待首次维护状态读取完成后再放行请求；运行期若遇存储闪断则沿用上一次已知状态，避免因数据库瞬断导致全站误入 503。
