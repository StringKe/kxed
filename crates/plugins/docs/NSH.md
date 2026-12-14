# Native Shell 插件（`nsh`）

为 [Native Shell（nsh.dev）](https://nsh.dev/zh-CN/) 跨平台 Native 客户端提供全栈服务端支撑：

1. **`.nshpkg` 签名包与 OTA 更新服务**：托管 `.nshpkg` 包与元数据（雪花主键、SHA-256 摘要、`min_runtime`、严格递增 `build` 防回滚），自动提供 `latest.json`、Ed25519 分离签名 `latest.json.sig`、多语言发行说明 `notes.<locale>.md`、同源资产下载与严格递增 `sequence` 的签名吊销列表 `revocations.json`（自动过滤已吊销包与密钥）。
2. **原生 App 整包更新服务（App Updates）**：支持按平台目标（`macos-aarch64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android`）发布归档、商店外链与 zstd 差分补丁。
3. **NSH Web 静态托管与开发代理**：托管 `nsh package --target web` 静态产物（`.wasm` `application/wasm` MIME、文件名或目录名带内容哈希的产物（如 `nsh.3ba3676485.wasm`、`browser.51da39d2f0/`、`assets/kx.<sha256>.png`）长缓存，`index.html`、`sw.js`、`manifest.webmanifest` 等固定名返回 `no-cache`，SPA 回退、路径穿越拦截），支持开发期一键反向代理 `nsh dev`。
4. **NSH TSX RPC 客户端生成**：通过 `generate_nsh_rpc_client` 从 `./app rpc describe` 产出适配 NSH QuickJS `fetch` 与 `nsh` `signal` 的类型安全客户端（默认 `SnowflakeId = string` 防 JS 53 位精度丢失）。
5. **服务端渲染与水合**。启用 `nsh-ssr` 后，同一应用按请求生成 HTML，浏览器接管后保留兼容的节点和用户输入。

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
    Ok(NshPage::new("手记", serde_json::json!({ "title": "沿着潮线走" }))
        .description("步行路线")
        .viewport(390, 844))
})?;
App::new().plugin(NshPlugin::new().with_ssr(ssr)).run().await
```

- `load` 在启动时读取构建产物中的 server/bundle.js、server/build-id 和 web/index.html，核对源码与模板的 SHA-256。只将 `web/` 作为静态目录。每个版本使用单独的目录，随进程切换版本，避免运行时覆盖正在使用的资源。
- 页面从 `/` 挂载。根路径、无扩展名路径和 `.html` 会调用异步加载器。其他扩展名按静态文件处理，缺失返回 404。显式指定对外 HTTP(S) 源，默认 canonical 用它和请求路径组成，省略查询参数。加载器能读到完整请求，在此完成鉴权、路由和异步取数。返回 `AppErr` 时沿用 kxed 的 HTTP 错误响应。
- `NshPage::new` 的第二个参数是可公开的 JSON 对象。两端读取 `host.params`。首屏数据写进 `#nsh-params`，页面声明的 `nsh/web` 的 `Head` 可以覆盖标题、语言、描述、canonical、meta 和 JSON-LD。不要传 Cookie、令牌、密钥或私有字段。`ServerOnly` 的 HTML、链接和图片也会发给访问者。
- 每个请求创建独立 QuickJS 和布局树。默认同时处理 4 个页面请求，每个请求的总预算为 2 秒，可用 `with_limits` 调整。请求先占名额再运行加载器，超额请求不运行加载器、直接返回 503；预算从占到名额起算，覆盖加载器、阻塞队列和渲染，超时返回 504；应用初始化或渲染错误返回 500。响应使用 `private, no-store`。
- 页面本身要用 404 或 410 渲染时（如商品下架），在加载器返回的 `NshPage` 上调用 `.status(StatusCode::GONE)`。只接受 2xx、404、410，传其他状态码会 panic；跳转和服务端错误请直接返回 `Err(AppErr)`。
- 生成的 RPC 客户端可用 `createNshRpcQuery(fetcher, { data: initial })` 接收首屏结果，包括 `null`。传初值会省略首次请求，调用 `refetch()` 可主动更新。省略第二个参数时仍立即请求。

### 布局与水合

服务端使用 nsh 的布局引擎、近似文本测量和参考视口。挂载树里的文字、标题、链接、图片与表单生成可直接阅读的 HTML。首屏由挂载矩形推算行列、间距和内边距，浏览器按可用宽度换行。字体、复杂叠层、动画、虚拟列表和视口分支会影响两端的几何，服务端只能输出实际挂载的内容。

浏览器用真实字体、视口和设备像素比重算，沿用 nsh 的绝对定位与事件系统。首次挂载按父节点、类型、标签和同级顺序匹配，稳定的 `testID` 可用于重排。失配的子树局部重建，兼容的输入框保留已输入的值、焦点和选区。成功后根节点标记 `data-nsh-hydrated="true"` 并发出冒泡的 `nsh:hydrated` 事件。脚本或 WASM 无法加载时，首屏正文和普通链接仍可用。

### 范围与回退

构建器针对 nsh 0.9.0，在临时目录适配原版 Web Player 和 Head，版本或关键代码不匹配时停止构建。当前支持根路径下的自包含 TSX 应用，服务端启用 `nsh-engine/js-core` 和 `nsh-base`。依赖浏览器、原生扩展或可选加密、压缩模块的逻辑放在客户端。服务端只处理首屏已就绪的事件，不等待网络、定时器或动画结束。站点需允许 nsh 的 WASM 运行和首屏内联样式。

`with_ssr`、`with_web_dir`、`with_web_dev_proxy` 和 `with_web` 以最后一次调用为准。需要回退到原有静态模式时，用原始 `nsh package --target web` 产物和 `with_web_dir`，并确保应用在没有首屏数据时也能自行取数。原有 OTA 和 SQL 功能仍按各自配置使用。

## 存储契约与可选默认实现

- 核心只依赖 `NshStore` trait，业务可通过 `NshPlugin::new().with_store(...)` 替换任意自定义存储。
- 内置零依赖 `MemoryNshStore`（默认）与可选 SQL 后端 `SqlNshStore`（开启 `nsh-sql` feature，支持 `NshTables::with_prefix(...)` / `NshTables::new(...)` 动态表名，默认 `kxed_nsh_*`，全表雪花主键）。

## 公开 HTTP 端点（默认前缀 `/_nsh`）

- `GET {prefix}/updates/{app_id}/{channel}/latest.json`：合并 App 整包与未吊销 OTA 包的更新清单。
- `GET {prefix}/updates/{app_id}/{channel}/latest.json.sig`：Ed25519 Base64 分离签名。
- `GET {prefix}/updates/{app_id}/{channel}/notes.<locale>.md`：多语言发行说明。
- `GET {prefix}/updates/{app_id}/{channel}/assets/{file_name}`：同源 `.nshpkg` / 归档 / 补丁下载（附 `X-Content-SHA256`）。
- `GET {prefix}/revocations/{app_id}/revocations.json`：最新签名吊销列表。
