# 维护模式

[参考手册](README.md)

用 `down` 暂停主站业务访问，维护结束后用 `up` 恢复。维护期间后台任务仍运行。滚动升级需要停止单个进程领取新任务时，使用[任务预排空](#在滚动升级时预排空任务)。

## 快速上手（CLI 命令）

```bash
./app down --dry-run
./app down --force --retry 60 --secret --message "服务维护中，请稍后重试"
./app up --dry-run
./app up
```

| 参数 | 作用 |
| --- | --- |
| `--dry-run` | `down` / `up` 预览目标范围，保留当前维护状态 |
| `--retry <SECS>` | 设置 503 响应头 `Retry-After` 的秒数，最小 `1`，默认 `60` |
| `--secret` | 自动生成 64 位十六进制随机放行口令，在终端输出一次免拦截访问路径 `bypass` |
| `--secret-stdin` | 从终端无回显输入或 stdin 首行读取自定义口令（32..=128 位字母、数字、`-`、`_`，不经命令行参数传递防审计日志泄露） |
| `--message <TEXT>` | 自定义 503 响应中的提示文案（默认 `the service is down for maintenance`） |

- `down` 修改状态时，非交互环境须传 `--force`。`--secret` 与 `--secret-stdin` 只能选一个。重复执行 `down` 会覆盖上一次设置。执行 `up` 后等待各进程刷新状态，用未持放行 Cookie 的请求确认业务恢复。
- **内部绕过验证**：运维人员在浏览器打开 `/_kxed/maintenance/<SECRET>` 后会写入会话级 `kxed_maintenance` Cookie（配置 `app.name`/`app.slug` 时自动命名为 `<slug>_maintenance`）并 302 跳回 `/`，此后该浏览器可正常访问业务页面；放行入口只存 blake3 哈希且按客户端 `ClientIp` 严格限流（单来源每分钟试错满 10 次回 429 `rate_limited`，单进程每分钟最多追踪 1000 个试错来源）。

## 响应格式与拦截范围

默认返回 503 JSON 错误响应：

```json
{"error":"maintenance","message":"服务维护中，请稍后重试"}
```

需要向浏览器展示自定义 HTML 维护页时，启动时注册 `App::maintenance_page`。框架将状态码设为 503，并按配置设置 `Retry-After` 秒数。页面若使用动态提示，先对提示做 HTML 转义。

<!-- 不编译：只展示注册方式，需放进应用入口 -->
```rust,ignore
use kxed::http::response::Html;

App::new().maintenance_page(|_: Option<&str>| {
    Html("<h1>服务维护中，请稍后重试</h1>")
})
```

| 流量与组件类别 | 维护期间行为 |
| --- | --- |
| 业务 HTTP 路由、静态文件挂载、未匹配路径、新 WebSocket 握手 | 拦截并返回 503（位于认证与安全中间件最外层） |
| 已建立的存量 WebSocket 连接 | 保持不断开 |
| `/healthz`、`/readyz`、`/metrics` 及独立运维端口 | 继续按实际状态响应，维护开关本身不会改变就绪状态 |
| [独立 HTTP 监听](HTTP.md#独立-http-监听) | 使用自己的路由，不自动继承主站维护拦截 |
| 后台 Task、Cron 调度、原生业务 TCP / UDP | 正常继续运行 |

## 状态来源与多进程

程序内可通过 `ctx.tasks()?.maintenance()` 与 `set_maintenance(..)` 读写 `Maintenance` 状态（支持 `Maintenance::generate_bypass_secret()`）。状态存储按应用配置自动选路：

1. **共享 Task 存储（优先）**：存入 Task 控制行，各节点按 `tasks.storage.poll_interval`（默认 100ms）同步，任一处执行 `down` 即覆盖全集群（命令输出 `scope: shared`）。
2. **业务 SQL 数据库（次选）**：未开启 Task 存储但配置了非内存 SQL `database.url` 时，自动在业务库创建单表 `kxed_task_control` 并每秒同步全集群。
3. **工作目录本地文件（兜底）**：纯无状态单机应用写入 `kxed-maintenance` 文件并每秒轮询（`scope: local`）；若配置声明了多进程集群（如 `fabric.seeds` 非空）或显式使用进程内内存 Task 存储，`down` 与 `up` 会以退出码 69 拒绝执行，防止只切单机导致集群状态分裂。

服务进程启动时会等待首次维护状态读取完成后再放行请求；运行期若遇存储闪断则沿用上一次已知状态，避免因数据库瞬断导致全站误入 503。

## 在滚动升级时预排空任务

`drain` 通过管理端口操作指定实例。`--status` 只读当前状态。`--wait` 发起预排空并等待在途 Task 和插件批次降到零，默认等待 30 秒、每 200 毫秒轮询一次。需要显式指定实例时传 `--addr <IP:PORT>`。

```bash
./app drain --status
./app drain --wait --timeout 30s --interval 200ms
```

核对 `draining` 与 `in_flight` 再决定何时停机。等待超时不会自动恢复领取。若放弃升级，在停机开始前执行 `./app drain --resume`。已经进入停机时恢复请求返回 409。`--resume --allow-shutting-down` 允许脚本把这个冲突当作成功退出，进程仍在停机。详见[任务排空接口](../../crates/runtime/docs/TASK.md#96-双-admission-gatedrain-和恢复)。
