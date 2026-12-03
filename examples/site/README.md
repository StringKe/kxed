# site

`kxed.dev` 官方站点源码：用 kxed 自身的 HTTP、Livecell 与 SDUI 构建产品首页、分区文档站、全文搜索、示例目录以及内嵌在文档页中的真实交互组件与后端沙盒。线上容器部署方式见 [Cloudflare Containers](../../deploy/cloudflare/README.md)。

## 核心看点

- **可缓存匿名首屏与按需挂载**：全站页面通过 `LivecellPlugin::cacheable_page` 输出带 `Cache-Control: public, max-age=300` 与 `ETag` 的无 Cookie 静态首屏（见 [LIVECELL](../../crates/livecell/docs/LIVECELL.md#可缓存的匿名首屏)）；仅当访客打开搜索框或操作实时示例时才建立 Livecell 会话，爬虫连续抓取不占页面配额。
- **声明式文档导航与长文自动拆页**：启动期将 `config/nav.toml` 收录的 Markdown 与 `examples/*/README.md` 一次性编译进内存；超过 80000 字节的长合同文档按 `config/parts.toml` 自动拆成独立子页并改写跨页锚点，历史旧地址由 `src/legacy.rs` 执行 `301` / `308` 规范跳转。
- **服务端语法高亮与内嵌前端资产**：Rust、TypeScript、Java、SQL、TOML 等代码在服务端直接着色；流程图在页面出现 `mermaid` 块时才按需加载 `/vendor/mermaid.min.js`（上游版本与许可证见 [assets/vendor/README.md](assets/vendor/README.md)）；`[http.compression]` 在进程内直接输出 br / gzip / zstd 压缩响应（见 [CONFIGURATION](../../docs/CONFIGURATION.md)）。
- **站点自托管后端能力演示**：站点进程自身真实运行 WebSocket 在线人数、Task、Event、Cron、Resident 与只读 RPC 六项能力，并为 `404` 与 `429` / `503` 提供不消耗 Livecell 渲染容量的静态兜底页。

| 站点路由 | 页面职责 |
| --- | --- |
| `/` | REST 与 RPC 真实请求对照、双实例验证入口与精选案例 |
| `/docs`、`/docs/<大区>`、`/docs/<大区>/<slug>` | 文档总览、各大区导读路径、正文章节（超长文档自动拆出 `/<短名>` 子页）与 `Ctrl+K` / `/` 全文搜索 |
| `/plugins` | 以导航清单生成的官方插件目录，可按用途、名称和 Cargo feature 浏览，详情继续使用 `/docs/reference/<slug>` |
| `/examples`、`/examples/<名字>` | 精选案例、按任务分组的完整示例目录与详情。场景名和稳定的工程 slug 取自 `examples/README.md` |
| `/live/ws`、`/api/docs/search`、`/_rpc/docs.search` | 在线人数的 Presence 端点，以及同一个只读文档检索 Procedure 的 REST 和 RPC 入口 |
| `/robots.txt`、`/sitemap.xml` | 启动期由已发布目录生成的搜索引擎索引，每条收录地址均由冒烟门禁逐一核对返回 `200` |

## 本地运行

在仓库根目录直接启动站点，默认读取本仓库 Markdown 文件并监听 `127.0.0.1:18084`（修改文档或 `config/nav.toml` 后重启进程即生效）：

```bash
cargo run --locked -p kxed-example-site
```

`config/site.toml` 支持的配置键：

| 键 | 默认 | 说明 |
| --- | --- | --- |
| `site.docs_root` | 本仓库根目录 | Markdown 根目录；容器镜像内通过 `KXED__SITE__DOCS_ROOT` 指向随镜像打包的文档目录 |
| `site.repository` | workspace 的 `repository` | 「查看源码」与「在 GitHub 上编辑此页」指向的仓库地址（须以 `https://github.com/` 开头） |
| `site.demos` | 无 | 置顶在线演示列表，每项含示例名 `example`、线上地址 `url` 与演示凭据说明 `note` |

## 验证请求

浏览器打开 `http://127.0.0.1:18084/`，在首页分别发送 REST 与 RPC 请求。在搜索框试搜「集群扩容」「OTP」或示例场景名，在插件目录按 Cargo feature 查找。在终端核对匿名首屏缓存头（无 `Set-Cookie`）、条件请求 `304` 与压缩响应：

```bash
curl --fail --silent -I -H 'Accept-Encoding: gzip' http://127.0.0.1:18084/docs/guide/start
```

运行站点单元与真实组件交互测试（核对示例块源码逐字一致、全站控件 ID 无冲突），以及针对运行中实例的全站链接、缓存与 SEO 冒烟门禁：

```bash
cargo test --locked -p kxed-example-site
cargo xtask cloudflare smoke http://127.0.0.1:18084
```

## 实时示例

Livecell、SDUI 与扩展指南文档中标记为 `rust,ignore demo=<主题>/<名字>` 的代码块，在站内上方挂载真实的交互式组件预览，下方展示 `src/demos/<主题>.rs` 中 `// demo: <名字>` 至 `// end` 之间逐字相同的源码。站点启动时由 `demos::verify` 强制校验注册名与代码一致性，失配即拒绝启动。

首页直接调用 `GET /api/docs/search` 和 `POST /_rpc/docs.search`，使用同一个只读 Procedure。以下后端示例嵌在对应教程中，页面可见时由 `assets/live.js` 发送 `site_attach` 挂载：

| 示例标识 | 嵌入教程 | 真实运行的后端能力 |
| --- | --- | --- |
| `presence/viewers` | WebSocket | `/live/ws` 绑定匿名编号加入 `presence.site` 与当前页 topic，实时推送本页与全站在线人数 |
| `task/doc-stats` | 后台任务 | 提交 `CountDocs` 统计各大区字数，展示排队、步进进度以及注入 503 后的自动重试 |
| `event/fan-out` | 事件 | 发布 `DocRead` 事件，由三个订阅者（含一个 `every_process`）各自写入执行回执 |
| `cron/heartbeat` | 定时任务 | `0 * * * * *` 每分钟触发一次并推送快照，浏览器端按快照自行倒数秒数 |
| `resident/likes` | Resident | 六个固定特性各对应一个常驻内存 Resident 实例，串行累加访客点赞数 |
| `rpc/docs-search` | 类型化 RPC | 调用公开只读 `#[query(name = "docs.search", public)]` 搜索文档标题并回显请求与响应 JSON |

## 公开演示的限额

公开站点允许匿名访客直接触发后端任务与事件，因此不接受任何自由文本广播（事件负载由服务端构造、点赞限定六个固定键、搜索词仅回显给本人），全部演示状态保存在有界进程内存中并在标签页切入后台时自动暂停推流：

| 受控对象 | 限额设置 | 设计依据与超限行为 |
| --- | --- | --- |
| 提交统计任务 | 每页面每分钟 3 次，全站每分钟 30 次；排队加运行上限 12 条 | 适配 `1/16 vCPU` 轻量容器规格；并发满额时提示稍后再试，记录最迟 20 秒释放名额 |
| 发布事件与执行记录 | 每页面每分钟 6 次，全站每分钟 60 次；环形缓冲保留最近 256 条 | 单次发布产生 3 条订阅记录，足够容纳最近一分钟全站动态 |
| 特性点赞 | 每页面每分钟 10 次，全站每分钟 120 次 | 仅固定 6 个 Resident key，`residents.idle_timeout = "0s"` 常驻内存，进程重启归零 |
| `docs.search` 查询 | 页面内每分钟 30 次、全站 300 次；直调 `/_rpc` 单来源每分钟 30 次 | 关键词限制 1..=40 字符，仅检索内存标题索引并最多返回 6 条 |
| `/live/ws` 在线连接 | 全站上限 256 条，单来源并发 6 条、每分钟新建 20 条（IPv6 按 `/64` 聚合） | 超限先发 `{"rejected":"busy"}` 再断连；标签页切到后台 60 秒后自动断开释放名额 |
| `/_livecell` 挂载与事件 | 单来源每分钟 60 次、突发 20 次（静态脚本与样式单独豁免） | 限频与连接表各自最多保留 4096 个活跃键，确保内存占用与访客规模脱钩 |

## 关键源码

| 文件或目录 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs)、[config/site.toml](config/site.toml) | 站点配置预检、文档库编译、静态资源路由与 `LivecellPlugin` 挂载 |
| [config/nav.toml](config/nav.toml)、[config/parts.toml](config/parts.toml) | 发版文档与插件目录、快速上手和专题路线、旧地址与拆分页映射 |
| [src/library/](src/library)、[src/catalog.rs](src/catalog.rs) | Markdown 双遍编译、服务端代码高亮、内存全文索引与 `examples/README.md` 目录解析 |
| [src/demos/](src/demos)、[src/live/](src/live) | 文档内嵌 SDUI 组件预览、六类后端实时演示以及公开访问限频与容量门控 |
| [src/pages/](src/pages)、[src/layout/](src/layout) | 首页、分区总览、文档详情、示例卡片页与响应式顶栏/侧栏骨架 |
| [src/legacy.rs](src/legacy.rs)、[src/seo.rs](src/seo.rs)、[src/meta/mod.rs](src/meta/mod.rs) | 旧路径 `301` / 尾斜杠 `308` 跳转、`sitemap.xml` 生成与每页独立 Open Graph / Canonical 注入 |
| [src/not_found.rs](src/not_found.rs)、[src/busy.rs](src/busy.rs) | 站点版式静态 `404` 页面与 `429` / `503` 自动倒计时重试兜底页 |
