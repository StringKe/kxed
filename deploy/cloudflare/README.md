# Cloudflare Containers

本目录用于部署 `kxed.dev` 官网与三个在线演示站：同一个 Cloudflare Worker 按请求 `Host` 将流量路由至四个独立的 Cloudflare Container，仅服务公开演示，不作为生产多实例拓扑参考。

| 访问地址 | 容器 Class | 对应示例 | 实例规格 | 状态与数据策略 |
| --- | --- | --- | --- | --- |
| `https://kxed.dev` | `Site` | [site](../../examples/site/README.md) | `lite` | Markdown 文档随镜像打包，启动时加载进内存 |
| `https://admin.kxed.dev` | `Admin` | full-admin | `basic` | 临时磁盘 SQLite，每次冷启动执行迁移并重置种子数据 |
| `https://foundation.kxed.dev` | `Foundation` | [livecell-foundation](../../examples/livecell-foundation/README.md) | `lite` | 进程内存存储，重启后回到初始种子状态 |
| `https://tenant.kxed.dev` | `Tenant` | [fly-tenant](../../examples/fly-tenant/README.md) | `basic` | 临时磁盘 SQLite，入口先跑 `migrate up` 再跑 `db seed --force` |

## 文件

- `wrangler.jsonc`：声明 Worker、四个容器及关联 Durable Object 绑定（`new_sqlite_classes` 迁移）与自定义域名；每个 class 固定 `max_instances: 1`，经 `getContainer` 路由到单实例。
- `src/index.ts`：按 `Host` 选择目标容器，注入 `X-Forwarded-For`（取 `CF-Connecting-IP`）与 `X-Forwarded-Proto`，并经 `container.fetch` 透传 WebSocket 升级以承载 Livecell 长连接。
- `containers/<容器>.Dockerfile`：基于 `linux/amd64` 的 `debian:bookworm-slim` 运行层，仅拷贝交叉编译好的二进制、配置与静态资源，不在镜像内编译。
- `package.json`：锁定 `wrangler` 4.166.0 与 `@cloudflare/containers` 0.3.7。

## 部署

前置条件：

- 已开通 Cloudflare Workers Paid 计划，且 `kxed.dev` 域名（zone）位于同一 Cloudflare 账户下（由 wrangler 自动配置 DNS 与证书）。
- 本机运行 Docker 或 OrbStack，并已安装 `cargo xtask doctor --for cloudflare` 要求的 `zig` 与 `cargo-zigbuild`。
- 已完成凭据配置：本机交互执行 `npx wrangler@4.166.0 login`，或无人值守环境注入 `CLOUDFLARE_API_TOKEN`（含 Workers 编辑权限）与 `CLOUDFLARE_ACCOUNT_ID`。

按顺序执行交叉编译、镜像推送部署与线上冒烟验证：

```bash
cargo xtask cloudflare build
cargo xtask cloudflare deploy
cargo xtask cloudflare smoke https://kxed.dev
```

各命令执行细节：

- **`build`**：调用 `cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.36` 交叉编译四个示例并校验 ELF 架构，在 `target/cloudflare/<容器>/` 生成构建上下文，自动写入 `KXED_ENV=production`、业务端口 `0.0.0.0:8080`、容器内运维端口 `127.0.0.1:9090` 与 `trusted_proxy.policy = "forwarded_headers"`（官网额外打包除 `third_party/` 与 `fuzz/` 外的仓库 Markdown）。
- **`deploy`**：先执行 `build`，随后在本目录运行 `npm ci` 与 `npx --yes wrangler@4.166.0 deploy` 构建推送镜像并更新 Worker。
- **`smoke`**：校验官网首页、各大区文档、实时演示首屏标记、gzip 压缩及全量 sitemap 链接直返 200；目标为 `https://<域名>` 时自动联测 `admin.`、`foundation.`、`tenant.` 三个子域（本机调试可用 `cargo xtask cloudflare smoke http://127.0.0.1:18084 foundation=http://127.0.0.1:18082` 按需追加）。

## 休眠与费用

容器空闲达到 `sleepAfter`（官网 30 分钟，三个演示站 10 分钟）后自动休眠停止计费；下次请求到达时触发 1 至 3 秒冷启动，从镜像重建全新临时磁盘并重生成随机 `app.key`，所有访客改动与旧会话随之清空。

官网实时计数（在线人数、任务、事件、计划触发与点赞）保存在进程内存，冷启动后归零；浏览器切入后台时立即停止页面流并在 60 秒后断开在线人数 WebSocket，无访客时照常进入休眠（限额见 [site README](../../examples/site/README.md#公开演示的限额)）。

规格配额：`lite` 为 1/16 vCPU、256 MiB 内存、2 GB 磁盘，`basic` 为 1/4 vCPU、1 GiB 内存、4 GB 磁盘（镜像体积不得超出对应规格磁盘上限）；Workers Paid 计划每月包含免费额度，超出单价与限制以 [Containers 定价](https://developers.cloudflare.com/containers/pricing/)、[平台限额](https://developers.cloudflare.com/containers/platform-details/limits/) 及 [Wrangler 配置文档](https://developers.cloudflare.com/workers/wrangler/configuration/#containers) 为准。
