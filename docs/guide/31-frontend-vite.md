# 前后端分离与 Vite 集成

导出 Vite 插件，同步 TypeScript 客户端，再验证 SPA 深链接和静态缓存。实际前端联调可直接运行[任务板](../../examples/web-spa/README.md)。

## 创建后端工程

新建 `Cargo.toml`。

```toml
[package]
name = "guide-frontend-vite"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["vite", "static-files", "security"] }
```

新建 `config/static_files.toml`，开启同源 SPA 托管并将产物目录指向 `dist`。

```toml
[spa]
dir = "dist"
```

新建 `src/main.rs`，注册只读查询 `visits.get`、变更接口 `visits.bump` 与默认安全中间件 `SecurityPlugin`。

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

## 在已有 Vite 工程接入后端

假定前端位于 `web/`。从 Rust 工程根目录导出插件。只测试后端托管时可直接跳到[验证](#验证)。

```bash
cargo run -- vite plugin web/kxed-vite.ts
cargo run -- vite plugin --check web/kxed-vite.ts
cargo run -- vite plugin --rev
```

每次升级后重新导出，`--check` 可检查文件版本是否匹配。

在 `web/vite.config.ts` 注册插件。

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  plugins: [kxed()],
})
```

子目录部署时，`base` 使用同源绝对路径。`/_rpc` 和 `/_rpc/ws` 仍从根路径转发，代理保留原始 `Host` 和 `Origin`。

插件支持三种后端模式（`backend.mode`）：

| 模式 | 适用场景 | 行为说明 |
| --- | --- | --- |
| `spawn`（默认） | POSIX 本地联调 | 插件分配会话内固定回环端口，后台执行 `cargo build` 并托管后端，通过 `server.addr_file` 与 `/readyz` 判就绪；编译失败时旧进程继续服务并推送 Vite overlay |
| `attach` | 外部工具管理进程、Windows 开发或联调集群 | 不启动后端，读取 `backend.addrFile`（默认 `<cacheDir>/kxed/addr.json`）或 `backend.target` 代理到既有服务；`vite preview` 同样走该模式 |
| `off` | Tauri 桌面端联调 | 不代理也不启动后端，仅同步类型（配合 `types.target: 'desktop'` 与 Vite `strictPort: true`） |

Vite 插件用 `rpc describe` 和 `rpc ts` 同步客户端。新建 `web/src/rpc.ts`。

```ts
import { autoTransport, createRpc, fetchTransport, wsTransport } from './kxed-rpc'

export const rpc = createRpc({
  transport: autoTransport(wsTransport('/_rpc/ws'), fetchTransport('')),
})
```

## 同源部署

把 `vite build` 生成的目录交给 `static_files.spa`。多实例需分发相同的资源，滚动升级时保留上一版的哈希文件。完整配置见[部署指南](../../deploy/PACKAGING.md#同源托管-vite-spa-产物)。

## 验证

在空白示例目录准备模拟前端产物并检查离线导出。此处会写入 `dist/` 和 `web/`，请避开真实前端目录。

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

预期输出如下。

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

另开终端验证 RPC、深链接和静态资源缓存。

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/_rpc/visits.bump -H 'Content-Type: application/json' -d '{}' ; echo
curl --fail --silent -H 'Accept: text/html' http://127.0.0.1:8080/dashboard/overview
curl --silent --include -H 'Accept: text/html' http://127.0.0.1:8080/dashboard/overview | tr -d '\r' | grep -i -E '^(cache-control|vary):' | sort
curl --silent --include http://127.0.0.1:8080/assets/app.js | tr -d '\r' | grep -i '^cache-control:'
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'Accept: text/html' http://127.0.0.1:8080/_rpc/nested/nope
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'Accept: text/html' http://127.0.0.1:8080/assets/missing.js
```

预期输出如下。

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

继续阅读 [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md)、[配置参考](../reference/CONFIGURATION.md)、[部署概览](../../deploy/PACKAGING.md#同源托管-vite-spa-产物)。
