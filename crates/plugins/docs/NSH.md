# Native Shell 更新与渲染

[官方插件](README.md)

用 `nsh` 和 `NshPlugin` 为 [Native Shell](https://nsh.dev/zh-CN/) 应用提供 `.nshpkg` 更新、静态托管和开发代理。需在进程内渲染 TSX 时再启用 `nsh-ssr`。分发与吊销复用[通用交付](DELIVERY.md)，默认保留 `/_nsh` 路径。

| 目标 | 做法 |
| --- | --- |
| 发布 `.nshpkg` | 指定 `min_runtime`，每次递增 `build`。清单含包的 SHA-256 摘要，另附 Ed25519 签名 |
| 吊销包或签名密钥 | 递增吊销清单的 `sequence`。更新清单会排除已吊销的包和已吊销密钥签发的包，`package.releaseKeyId` 标明签发密钥。`revocations.json.sig` 对响应体字节签名，客户端校验见[交付手册](DELIVERY.md#客户端如何校验吊销表) |
| 更新原生应用 | 按 `macos-aarch64`、`windows-x86_64`、`linux-x86_64`、`ios` 或 `android` 配置归档、商店链接或 zstd 差分补丁 |
| 复用共享控制面 | 应用同时注册 `DeliveryPlugin` 时调用 `NshPlugin::new().with_shared_delivery()` 共享同一个 `DeliveryHandle` 与发版吊销表 |
| 生成 TSX 客户端 | 用 [TypeScript 生成器](RPC-TS.md#多端目标与本地描述合并) 的 `--target nsh` 选项。需要响应式查询时加 `--nsh-signals` |
| 在浏览器运行 | [托管静态产物](#静态托管与开发代理)，或[由 kxed 渲染首屏](#在-kxed-进程内渲染-tsx) |

## 静态托管与开发代理

开发时用 `with_web_dev_proxy(mount_path, upstream_url)` 代理本地开发服务器。发布时用 `with_web_dir(mount_path, dist_dir)` 挂载打包产物。也可以在 `nsh.toml` 中设置 `web_mount_path`，再选择 `web_dist_dir` 或 `web_dev_proxy_url`。代理地址须以 HTTP 或 HTTPS 开头。

```toml
# config/nsh.toml
prefix = "/_nsh"
web_mount_path = "/app"
web_dist_dir = "dist/web"
```

该配置把更新服务和页面分别挂在 `/_nsh` 与 `/app` 下。只配置页面挂载路径，没有产物目录或代理地址时，不会注册静态站点。

| 请求 | 静态托管的响应 |
| --- | --- |
| `/nsh.3ba3676485.wasm`、`browser.51da39d2f0/` 下的文件、`assets/kx.<sha256>.png` | `Cache-Control: public, max-age=31536000, immutable`。`.wasm` 的类型为 `application/wasm` |
| 根目录的 `index.html`、`sw.js`、`manifest.webmanifest` 等固定文件名 | `Cache-Control: no-cache`，每次使用前重新验证 |
| 文件不存在 | 无扩展名或以 `.html` 结尾时回退到 `index.html`，其他扩展名返回 404 |
| 路径穿越 | 拒绝请求，返回 400 |

缓存只看托管目录内的相对路径。文件名或目录名按点分隔，首段之后有一段为至少 10 位十六进制数时，插件视为内容哈希。更新这类文件时要更换路径。使用 CDN 时，跨源 `fetch` 读取 WASM 的目录应保留 [CORS](HTTP-SECURITY.md#静态资源与-cors)。

## 在 kxed 进程内渲染 TSX

依赖 `kxed` 时开启 `nsh-ssr`，它已包含 `nsh`。先按[手记示例](../../kxed/examples/nsh-ssr/README.md)构建站点。浏览器和 Rust 使用同一份 TSX，Node 只参与构建。线上运行 kxed 和对应版本的站点文件，无需额外的 Node 服务。

<!-- 不编译：此片段位于应用的异步入口，完整可运行代码在手记示例中。 -->
```rust,ignore
use kxed::plugins::nsh::{NshPage, NshPlugin, NshSsr};
use kxed::prelude::*;

let ssr = NshSsr::load("target/nsh-site", "https://notes.example.org", |request| async move {
    if request.uri().path() != "/" {
        return Err(AppErr::not_found());
    }
    Ok(NshPage::new("手记", kxed::serde_json::json!({ "title": "沿着潮线走" }))
        .description("步行路线")
        .viewport(390, 844))
})?;
App::new().plugin(NshPlugin::new().with_ssr(ssr)).run().await
```

### 加载站点和首屏数据

1. `load` 在启动时读取构建产物。`server/` 下需要 `bundle.js` 和 `build-id`，`web/` 下需要 `index.html`。加载时核对源码与模板的 SHA-256。只公开 `web/`。每版用独立目录，随进程切换。
2. `/`、无扩展名路径和 `.html` 路径交给异步加载器。加载器收到完整请求，负责路由、鉴权和取数。其他扩展名按静态文件处理，缺失返回 404。个人页、登录页等不需要直出的路由用 `with_unrendered_routes(["/me", "/login"])` 列出，按路径段匹配（`/me` 命中 `/me/settings`，不命中 `/members`）。命中的请求直接返回未渲染的 `index.html`（`no-cache`），由浏览器自行挂载和取数，不占渲染名额，也不运行加载器，所以加载器里的鉴权不作用于这些路由，接口仍须自行鉴权。浏览器读到的 `host.params` 是 `{}`。根路径 `/` 会命中全部页面，传入时返回错误；整站不直出时改用 `with_web_dir`。
3. 将可公开的 JSON 对象传给 `NshPage::new`。首屏数据写入 `#nsh-params`，两端通过 `host.params` 读取。`ServerOnly` 的 HTML、链接和图片也会发给访问者。不要传 Cookie、令牌、密钥或私有字段。

入口页要带应用自己的样式或 noscript 兜底时，在应用根目录放两个可选文件，构建器在算构建 ID 之前写入模板。构建后不要再改 `index.html`，否则加载时构建 ID 对不上。

| 文件 | 去向 |
| --- | --- |
| `kxed-head.html` | 原样接在 `</head>` 前，例如 `<link rel="stylesheet">` 或 `<style>`。直出页和未渲染页都带 |
| `kxed-noscript.html` | 换掉模板自带 noscript 的内容。直出页把它原样放在 `#app` 之后，不放模板自带的那条「需要 JavaScript」提示 |

`kxed-noscript.html` 换掉的是模板本身，`with_unrendered_routes` 的页面和纯静态托管时同样只剩这段内容，不再有模板自带的提示；只放样式时，禁用 JS 的访客在这些页面看到空白，需要提示就把文字一起写进片段。构建器随 kxed 检出发布，升级 kxed 后用同一检出里的 `build.mjs` 重新构建，旧构建器不认识这两个文件。

两个片段不能包含 `<html`、`<head`、`<title`、`<body`、`<noscript`、`<div id="app"` 等模板切分标记，否则构建失败。都不提供时模板和直出页与之前一致。

默认 canonical 由指定的对外 HTTP(S) 源和请求路径组成，去掉查询参数。用 `nsh/web` 的 `Head` 覆盖标题、语言、描述、canonical、meta 和 JSON-LD。

RPC 客户端用统一的 `createRpcQuery` / `rpc` 客户端复用首屏结果。

### 页面状态与超时

每个页面请求独占 QuickJS 实例和布局树，默认最多并发 4 个。拿到名额后开始计时，加载器、阻塞队列、引擎启动和渲染共用 2 秒。用 `with_limits(parallelism, budget)` 调整，并发数须为正且不超过 `Semaphore::MAX_PERMITS`，超时须大于零且不超过 60 秒。

| 情形 | 结果 |
| --- | --- |
| 需要渲染自定义错误页 | 在 `NshPage` 上调用 `.status(StatusCode::NOT_FOUND)` 返回 404，或 `.status(StatusCode::GONE)` 返回 410，例如商品已下架 |
| 跳转或服务端错误 | 加载器直接返回 `Err(AppErr)`。`NshPage::status` 只接受 2xx、404、410，其他值会 panic |
| 并发名额已满 | 立即返回 503，不运行加载器 |
| 超过总时限 | 返回 504。检查加载器耗时和排队时间 |
| 应用初始化或渲染失败 | 返回 500，检查服务端脚本和模板 |

渲染出的 HTML 默认返回 200，缓存策略为 `private, no-store`。

首屏 `<Image>` 默认仅允许站内和内联图片。远程图片用 `with_network_hosts(["cdn.example.com"])` 声明主机。`*.example.com` 匹配子域，`*` 放行任意主机，非法模式会返回错误。未命中的主机不输出 `src`，浏览器接管后再加载。

该列表只控制服务端输出的图片地址。服务端脚本没有 HTTP 或套接字访问能力。检查页面安全策略时还要核对 `img-src`，否则已有 `src` 的图片仍可能被浏览器拦截。

### 布局与水合

服务端用参考视口和估算的文字尺寸排版，只输出已挂载的文字、标题、链接、图片与表单。首屏根据挂载矩形推算行列和间距，按可用宽度换行。脚本或 WASM 加载失败时仍可阅读正文、打开普通链接。

浏览器用实际字体、视口和像素比重算绝对位置，接管事件。叠层、动画、虚拟列表和视口分支可能改变布局。

- 首次挂载按父节点、类型、标签和同级顺序匹配。列表会重排时，设置稳定的 `testID`。
- 不匹配的子树局部重建。兼容的输入框保留输入值、焦点和选区。
- 水合成功后，根节点标记 `data-nsh-hydrated="true"`，并发出冒泡的 `nsh:hydrated` 事件。

### 范围与回退

构建器在临时目录适配 nsh 0.9.0 的 Web Player 和 Head。版本或关键代码不匹配时停止构建。

- 站点挂在根路径，允许执行 WASM 和加载首屏内联样式。
- 服务端仅启用 `nsh-engine/js-core` 和 `nsh-base`，只处理首屏已就绪的事件。浏览器、原生扩展、`crypto.subtle` 和压缩模块留给客户端。不要依赖网络、定时器或动画完成首屏。
- 服务端提供 `crypto.getRandomValues` 和 `crypto.randomUUID`。每次渲染由宿主 CSPRNG 取 4096 字节，两者都从这池字节里取，单次渲染约够 256 个 UUID，用完即抛错，渲染返回 500。同一页面两端各取各的随机数，不要把它们输出到需要水合匹配的位置。
- `with_ssr`、`with_web_dir`、`with_web_dev_proxy` 和 `with_web` 以最后一次调用为准。回退时用 `with_web_dir` 挂载原始 Web 产物，确认客户端在没有首屏数据时能自行取数。OTA 和 SQL 配置保持不变。

## 存储契约与可选默认实现

默认使用 `MemoryNshStore`（内部委托 `MemoryDeliveryStore`）。自定义存储实现 `NshStore`，通过 `NshPlugin::new().with_store(...)` 注入。

需要持久化时，启用 `nsh-sql`，注册 `SeaOrmPlugin`，调用 `with_sql_store()`。`SqlNshStore` 默认复用 `kxed_nsh_*` 表和雪花主键（底层委托 `SqlDeliveryStore`）。用 `NshTables::with_prefix(...)` 或 `NshTables::new(...)` 指定表名，再传给 `with_tables(...)`。

### 共用发布记录

将 `NshPlugin::new().with_shared_delivery()` 与注册好的 `DeliveryPlugin` 一起使用。两者前缀不同，客户端可从各自路径读取同一份版本和吊销记录。前缀相同，NSH 跳过重复挂载的更新路由。独立模式可以在 `nsh.toml` 中配置 `signing_key_base64`，共享模式则从交付句柄读取签名能力。

发布用 `NshHandle::publish_package`，原生底座用 `publish_app_release`。排查更新时，先比较应用标识、渠道、构建号和最低运行时，再查看最新吊销列表。未配置签名密钥时，读取更新清单的独立签名会返回 404。

## 公开 HTTP 端点（默认前缀 `/_nsh`）

下表列出 Native Shell 常用路径。底层[共用路由](../src/nsh/http.rs)也支持 Tauri、Sparkle、分包和吊销签名，完整路径见[交付手册](DELIVERY.md#公开-http-端点默认前缀-_delivery)。

| GET 路径 | 返回内容 |
| --- | --- |
| `{prefix}/updates/{app_id}/{channel}/latest.json` | 原生整包与未吊销 OTA 包的更新清单 |
| `{prefix}/updates/{app_id}/{channel}/latest.json.sig` | Base64 编码的 Ed25519 分离签名 |
| `{prefix}/updates/{app_id}/{channel}/notes.<locale>.md` | 指定语言的发行说明 |
| `{prefix}/updates/{app_id}/{channel}/assets/{file_name}` | 同源 `.nshpkg`、归档或补丁，附 `X-Content-SHA256` |
| `{prefix}/revocations/{app_id}/revocations.json` | 最新的签名吊销清单 |
