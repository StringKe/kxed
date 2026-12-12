# 前后端分离与 Vite 集成

本篇用 `./app vite plugin` 导出单文件 Vite 插件，演示零配置同源代理、自动同步 TypeScript RPC 客户端，以及用 `static_files.spa` 在生产同源托管前端产物。

## 创建后端工程

工程基础见 [第一个应用](01-start.md) 与 [Procedure](02-procedures.md)。

第 1 步，新建 `Cargo.toml`，启用 `vite`（自动包含 `rpc-ts`）、`static-files` 与 `security` 特性：

```toml
[package]
name = "guide-frontend-vite"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["vite", "static-files", "security"] }
```

第 2 步，新建 `config/static_files.toml`，开启同源 SPA 托管并将产物目录指向 `dist`：

```toml
[spa]
dir = "dist"
```

第 3 步，新建 `src/main.rs`，注册只读查询 `visits.get`、变更接口 `visits.bump` 与默认安全中间件 `SecurityPlugin`：

```rust
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::sync::atomic::{AtomicI64, Ordering};

static VISITS: AtomicI64 = AtomicI64::new(0);

#[derive(Serialize, Deserialize, ToSchema)]
struct VisitReply {
    visits: i64,
}

#[query(name = "visits.get", public)]
async fn get_visits(_ctx: &AppCtx) -> Result<VisitReply, AppErr> {
    Ok(VisitReply { visits: VISITS.load(Ordering::Relaxed) })
}

#[mutation(name = "visits.bump", public)]
async fn bump_visits(_ctx: &AppCtx) -> Result<VisitReply, AppErr> {
    let next = VISITS.fetch_add(1, Ordering::Relaxed) + 1;
    Ok(VisitReply { visits: next })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .run()
        .await
}
```

## 为什么用同源代理

前后端分离开发时最常见的弯路是把 `http://localhost:5173` 塞进 `security.cors.allow_origins`，并为了跨源 Cookie 放宽 `SameSite` 与 WebSocket Origin 校验。这样做会让开发环境与生产环境跑在两套安全规则下。

kxed 的 Vite 插件反过来把 `/_rpc`（含 WebSocket）同源代理到后端，代理保持原始 `Host` 与 `Origin`（`changeOrigin: false`，不启用 `rewriteWsOrigin`）。浏览器只与 Vite 同源通信，后端的 CORS、无状态 CSRF 与 `security.cors.enforce_websocket_origin` 门禁全部保持默认收紧状态，无需任何开发期特例配置。

## 导出 Vite 插件与前端接线

kxed 不向 npm 发布插件包，而是把单文件插件内嵌在二进制中，保证插件与当前框架版本始终一致。在仓库根目录先导出插件并提交进前端工程：

```bash
cargo run -- vite plugin web/kxed-vite.ts
cargo run -- vite plugin --check web/kxed-vite.ts
cargo run -- vite plugin --rev
```

- 升级 kxed 后重跑一次 `vite plugin` 更新文件；前端 CI 用 `--check` 逐字节校验是否漂移。
- 插件启动预检会调用 `vite plugin --rev` 核对内嵌版本号，不一致时在终端打印告警。

在前端目录 `web/` 下新建 `web/vite.config.ts`，常规「仓库根为 Cargo 工程、前端在 `web/`」布局无需传参：

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  plugins: [kxed()],
})
```

子路径多 SPA 前端可在 `vite.config.ts` 中直接设置同源绝对路径 `base`（例如 `base: '/games/wingo/'`）；插件仍将 `proxy.prefixes`（默认 `['/_rpc']`）挂在根路径 `/_rpc`，拒绝相对路径（如 `./`）或带协议头的 `base`。

插件支持三种后端模式（`backend.mode`）：

| 模式 | 适用场景 | 行为说明 |
| --- | --- | --- |
| `spawn`（默认） | POSIX 本地联调 | 插件分配会话内固定回环端口，后台执行 `cargo build` 并托管后端，通过 `server.addr_file` 与 `/readyz` 判就绪；编译失败时旧进程继续服务并推送 Vite overlay |
| `attach` | 外部工具管理进程、Windows 开发或联调集群 | 不启动后端，读取 `backend.addrFile`（默认 `<cacheDir>/kxed/addr.json`）或 `backend.target` 代理到既有服务；`vite preview` 同样走该模式 |
| `off` | Tauri 桌面端联调 | 不代理也不启动后端，仅同步类型（配合 `types.target: 'desktop'` 与 Vite `strictPort: true`） |

在 `web/src/rpc.ts` 用 3 行代码完成客户端接线，同源相对路径在开发代理与生产同源托管下都无需改写：

```ts
import { autoTransport, createRpc, fetchTransport, wsTransport } from './kxed-rpc'

export const rpc = createRpc({
  transport: autoTransport(wsTransport('/_rpc/ws'), fetchTransport('')),
})
```

## 类型自动同步链路

类型只有一条单一来源链路，插件不重写代码生成器，而是直接串联二进制自带的两个离线命令：

```mermaid
flowchart LR
    proc["Rust #[query] / #[mutation] / #[subscription]"] --> desc["<bin> rpc describe<br/>离线 · 纯 JSON"]
    desc --> ts["<bin> rpc ts - -<br/>stdin -> stdout"]
    ts --> cmp["插件逐字节比对<br/>仅变更时原子写 web/src/kxed-rpc.ts"]
    cmp --> hmr["Vite HMR 传播<br/>API_VERSION 变更整页刷新"]
```

- **离线无副作用**：`rpc describe` 不连数据库或 Redis，不要求登录身份，也不依赖服务已就绪。
- **避免 HMR 风暴**：插件逐字节比较生成结果，未变化时不写盘；变更时用同目录临时文件加 `rename` 原子替换，仅在 `API_VERSION` 变化时触发整页刷新。
- **CI 与构建门禁**：建议将 `web/src/kxed-rpc.ts` 提交进仓库，使纯前端 CI 无需 Rust 工具链也能类型检查；在 `vite.config.ts` 设 `types: { check: true }`，或在 CI 跑 `rpc describe | rpc ts --check - web/src/kxed-rpc.ts` 阻止合同漂移。

## 生产同源托管与独立 CDN

### 同源托管（默认推荐）

将 `vite build` 产出的 `dist/` 交给 `static_files.spa` 同源托管，前后端共享同一域名、Cookie 会话与安全策略。核心默认行为如下：

| 配置键 | 默认值 | 行为说明 |
| --- | --- | --- |
| `static_files.spa.dir` | 未设 | 设置即启用；目录缺失、不可读或与应用自定义 `fallback` 冲突时启动直接失败 |
| `static_files.spa.index` | `index.html` | 必须存在于 `dir` 内；仅在无业务路由命中、末段不含 `.`、`Accept` 含 `text/html` 且不在 `api_prefixes` 下时回退 200 |
| `static_files.spa.immutable` | `["assets/**"]` | 命中这些 glob 的文件返回 `Cache-Control: public, max-age=31536000, immutable`；其余文件（含 `index.html`）返回 `no-cache` 与 blake3 内容哈希 ETag；Vite 默认把带哈希产物放进 `assets/`，无需改动 |
| `static_files.spa.api_prefixes` | `["/_rpc", "/_livecell"]` | 这些前缀下未命中的请求恒返回 `404`，绝不回退 HTML；缺失静态资源同样返回 `404` |
| `static_files.spa.csp` | 空串 | 留空时仅对 SPA 响应写入收紧的默认 SPA CSP（不含 `unsafe-inline`），不放宽业务接口全局 `default-src 'none'` |

SPA 回退与静态文件同样经过 `SecurityPlugin`、`AuthPlugin` 与 `security.trusted_hosts` 层，且响应附带 `Vary: Accept`，避免缓存把 HTML 与 `404` 混用；`/healthz`、`/readyz` 与 `/metrics` 不受影响。

### 多 SPA 托管与伪静态

多个独立前端应用共享同一 kxed 进程时，改用 `static_files.spas` 数组替代单一 `static_files.spa`，按 `route`（子路径前缀，如 `/games/wingo`）或 `host`（主机名）分派到各自产物目录。对应前端同步在 `vite.config.ts` 中配置匹配的 `base`（如 `base: '/games/wingo/'`），开发期与生产期的 `fetch('/_rpc/...')` 及 `wsTransport('/_rpc/ws')` 仍统一命中根路径 `/_rpc`。

开启 `clean_urls` 后，无后缀路径会自动探测同名 `.html` 或目录下的 `index.html`；配置 `fallback_extensions = [".html"]` 后，形如 `/articles/123.html` 的伪静态深链接会放行回退到 SPA `index.html`，而不被末段含 `.` 的静态资源规则拦截为 `404`。需要搜索引擎首屏直出正文的强 SEO 伪静态，请使用服务端路由渲染或构建期预渲染 HTML，而不依赖 SPA 回退。

### 独立 CDN 跨源形态

若前端产物必须托管在独立 CDN 域名，后端在 `security.cors.allow_origins` 中登记精确前端源（最多 128 项，不与 `security.cors.allow_credentials` 同用 `*`）。客户端改为显式传入 HTTPS 基址与 Bearer Token（`fetchTransport(base, { token })`），WebSocket 通过 `bearer.<token>` 子协议鉴权，不把凭据放进 URL 或 `VITE_*` 静态环境变量。

### N>1 多实例部署要点

- **全副本产物一致与 ETag 稳定**：将 `dist/` 直接打进应用镜像可保证各节点内容一致；`static_files.spa` 对非 `assets` 文件以 blake3 内容哈希计算 ETag，各副本 mtime 不同也不会引起 `304` 重验证抖动。
- **滚动发布旧资源 404 窗口**：旧页签在发版窗口内请求上一版哈希脚本可能命中新节点 `404`；可在镜像中保留上一版 `assets/` 或将静态资产放 CDN 保留历史版本，并在前端监听 `vite:preloadError` 整页刷新；接口不兼容时由 `rpc.min_api_version` 返回 `426` 提示刷新。
- **共享状态与长连接**：N>1 下须为会话配置共享存储（Redis 或 SQL），`/_rpc/ws` 单连接绑定单节点，节点重启时客户端按可靠订阅自动续订恢复。

## 验证

先准备模拟的 `dist/` 构建产物，验证离线导出插件（`--check`、`--rev`）与离线类型管道（`rpc describe | rpc ts`）：

```bash exec
mkdir -p dist/assets web/src
printf '<!doctype html><html><body>spa-ok</body></html>\n' > dist/index.html
printf 'console.log("ok");\n' > dist/assets/app.js
cargo run -- vite plugin web/kxed-vite.ts
cargo run -- vite plugin --check web/kxed-vite.ts
cargo run -- vite plugin --rev | grep -E '^[0-9]+\.[0-9]+\.[0-9]+' >/dev/null && echo rev-ok
cargo run -- rpc describe | cargo run -- rpc ts - web/src/kxed-rpc.ts
cargo run -- rpc describe | cargo run -- rpc ts --check - web/src/kxed-rpc.ts
```

预期输出：

```text output
wrote web/kxed-vite.ts
web/kxed-vite.ts is up to date
rev-ok
wrote web/src/kxed-rpc.ts
web/src/kxed-rpc.ts is up to date
```

启动服务：

```bash run
cargo run
```

依次验证 `/_rpc` 变更调用、SPA 深链接回退与 `no-cache`/`Vary: Accept` 头、`/assets/*` 不可变缓存、以及未命中 API 前缀与缺失资源恒返回 `404`：

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/_rpc/visits.bump -H 'Content-Type: application/json' -d '{}' ; echo
curl --fail --silent -H 'Accept: text/html' http://127.0.0.1:8080/dashboard/overview
curl --silent --include -H 'Accept: text/html' http://127.0.0.1:8080/dashboard/overview | tr -d '\r' | grep -i -E '^(cache-control|vary):' | sort
curl --silent --include http://127.0.0.1:8080/assets/app.js | tr -d '\r' | grep -i '^cache-control:'
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'Accept: text/html' http://127.0.0.1:8080/_rpc/nested/nope
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'Accept: text/html' http://127.0.0.1:8080/assets/missing.js
```

预期输出：

```text output
{"visits":1}
<!doctype html><html><body>spa-ok</body></html>
cache-control: no-cache
vary: Accept
cache-control: public, max-age=31536000, immutable
404
404
```

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动 Vite 时报错提示缺少 `rpc ts` 命令 | 后端未启用 `rpc-ts` 或 `vite` 特性 | 在 `Cargo.toml` 为 `kxed` 启用 `vite` 特性，或在 `backend.build` 传入 `--features vite` |
| 前端返回 `403`（`rpc_cross_site_denied`）或 WS 握手 `403` | 请求绕过 Vite 代理直连后端端口，或配置了 `security.trusted_hosts` 却漏写 Vite 主机端口 | 开发期一律通过 Vite 地址访问；启用 `security.trusted_hosts` 时把 Vite 主机端口加入白名单 |
| 配置了 `static_files.spa.dir` 但启动失败 | 产物目录或 `index.html` 不存在，或应用同时注册了自定义 `fallback` | 先执行 `vite build` 产出目录，或移除冲突的自定义 `fallback` |
| 开发期所有请求共享同一限流桶 | 经本机 Vite 代理后后端看到的对端地址均为 `127.0.0.1` | 属回环代理正常现象，本地压测时在开发环境配置临时放宽限流阈值，不改生产配置 |

## 参考

- [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md)：传输器选型、流式订阅与类型映射规则
- [配置参考](../CONFIGURATION.md)：`static_files.spa.*`、`server.addr_file` 与 `security.cors.*` 完整配置项
- [部署概览](../../deploy/README.md#同源托管-vite-spa-产物)：带 Node 构建阶段的多阶段 Dockerfile 与容器预检说明
