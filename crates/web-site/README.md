# kxed-web-site

同一进程可以按域名和路径选用不同的登录策略、站点语言与模板。页面也可以复用本包生成元数据、带指纹的资源路径和 PWA 响应。使用主包时从 `kxed::http` 导入，独立使用从 `kxed_web_site` 导入。

| 场景 | 模块 |
| --- | --- |
| 按主机名选择站点、读取捕获参数 | `site` 中的 `SitePolicy`、`HostCaptures` 和 `AppCtxSite` |
| 生成 HTML 元数据、OpenGraph 或 JSON-LD | `head` |
| 引用带指纹的静态文件 | `asset_manifest` |
| 返回 Web App Manifest 或 Service Worker | `pwa` |
| 控制爬虫访问并生成站点地图 | `seo`、`sitemap` |
| 根据弱 ETag 判断内容是否变化 | `etag` |

## 按域名隔离登录策略

顶层路由、`Router::host`、`hosts`、`host_pattern` 和路径组都可通过 `with_site_policy` 指定策略。先选择精确域名、域名模式或默认站点，再合并站内最长匹配路径前缀的策略。使用主包的 `kxed::http::extract::HostCaptures` 读取命名参数。例如 `"{slug}.edge.test"` 命中后，用 `captures.get("slug")` 取值。

| `SitePolicy::new().with_auth(...)` | 适用场景 | 认证层的行为 |
| --- | --- | --- |
| `SiteAuthPolicy::Default` | 沿用进程或父组策略 | 不覆盖已有认证规则 |
| `Required` | 默认要求登录的后台 | 优先于全局匿名路径和其他域名的公开路由。插件登记的登录页、静态资源等框架入口仍可访问 |
| `Anonymous` | 未登录也能浏览的页面 | 有凭据时仍可解析身份，没登录时允许继续 |
| `Passthrough` | 自行校验入站凭据的独立域名 | 跳过认证层的凭据提取与校验，保留 `Authorization`，不注入 Cookie 身份 |

例如后台占用主域名根路径，公开短链用其他域名的 `GET /{code}`。顶层声明 `Required`，后台的 `/docs` 组设为 `Anonymous`。只有短链域名使用 `with_stateless_session()` 和 `Passthrough`。同时请求两个域名上的 `/funnels`，后台应要求认证，短链站按自己的路由返回结果。完整装配与断言见[多域名根路径用例](../kxed/tests/multihost_root_panel.rs)。

认证、会话、跨站请求保护和语言分别配置。`with_session_cookie` 覆盖当前站点的 Cookie 属性。`with_frame_ancestors`、`with_csrf` 和 `with_max_body_bytes` 配置站点安全策略。`with_locale`、`with_locale_catalog`、`with_template_namespace`、`with_error_pages_dir` 控制语言、模板与错误页。可对照[多站点测试](../kxed/tests/integration/multi_site.rs)和[模板回退测试](../kxed/tests/integration/multi_site_i18n_templates.rs)。

请求中直接提取 `SitePolicy`，没有附加策略时得到默认值。`AppCtxSite` 为 `kxed_core::AppCtx` 提供 `site_policy()`，未附加策略时返回 `None`。详见 [HTTP 路由说明](../../docs/reference/HTTP.md)。

## 资源指纹与条件请求

`AssetManifest::scan_dir("/static", dir)` 遍历资源目录，按文件内容生成 BLAKE3 摘要的前 8 位十六进制字符。目录不存在或参数指向普通文件时返回错误。解析后位于目录外的文件不会进入清单。构建产物变化后要重新扫描。

| 操作 | 结果 |
| --- | --- |
| `manifest.url("/static/app.css")` | 已收录时追加 `?h=<指纹>`，未收录时返回原路径 |
| 路径已有查询参数或片段 | 保留原查询和片段，已有 `h` 参数时不覆盖 |
| `manifest.matches_query(path, query)` | 仅有完全匹配的 `h` 值时返回真。不要只按参数名判定资源版本 |

`Etagged(value)` 返回带弱 ETag 的 JSON。自定义响应可用 `attach_weak_etag(&mut response, &bytes)`。独立宿主在请求开始时用 `IfNoneMatch::of` 读取 GET 或 HEAD 请求，在返回前调用 `revalidate`。成功响应命中时改为 304，保留缓存相关头，移除正文及正文描述头，旧正文交还调用方释放。见[实现与示例](src/etag.rs)。

## 发布 Web Manifest 和 Service Worker

[Solid SSR 示例](../kxed/examples/web-ssr-solid/README.md)把 `/manifest.webmanifest`、`/sw.js` 和图标路由与前端应用一起挂载。[服务端入口](../kxed/examples/web-ssr-solid/main.rs)负责返回资源，浏览器注册与更新见 [Solid 客户端](../../clients/solid/README.md)。

1. 用 `WebManifest::new(name)` 声明名称，设置 `id`、`short_name`、`description`、`start_url`、`scope` 和 `display`。按需补充方向、背景色、主题色、语言、文字方向和类别。
2. 用 `ManifestIcon`、`ManifestShortcut`、`ManifestScreenshot`、`ManifestRelatedApplication` 添加图标、快捷方式、截图和关联应用。`prefer_related_applications` 控制关联应用偏好。
3. 在 HTML 头部引用清单。检查响应类型为 `application/manifest+json`，含 `Cache-Control: no-cache` 和弱 ETag。脚本由 `service_worker_response(js_body, Some("/"))` 返回 JavaScript 和 `no-cache`，可选作用域作为 `Service-Worker-Allowed` 返回。无效头值会被忽略。
4. 若清单能打开却没有可用图标，直接检查清单中的资源地址。脚本请求返回页面 HTML 时检查路由优先级，避免 SPA 回退接管脚本路径。可对照[PWA 响应测试](src/pwa/tests.rs)。

## 页面元数据与站点地图

- `PageHead` 组合 `HeadAlternate`、`HeadPreload`、`OpenGraph` 与 `TwitterCard`。结构化数据用 `ArticleJsonLd` 或 `SoftwareJsonLd`，通过 `serialize_json_ld` 序列化后再插入页面。
- `seo::RobotsTxt` 生成抓取规则，`XRobotsTag` 可给响应加索引指令。访问限制依靠前面的站点认证和业务授权。`LlmsTxt` 组织链接和文档，`llms_full_txt()` 输出全文，`llms_response` 处理 Markdown 响应。
- `sitemap::SitemapWriter` 用 `push_loc`、`push`、`push_localized_cluster` 写入链接、图片或语言变体。默认每份最多 50,000 条、50 MiB。`finish()` 返回所有分片，用 `SitemapIndexWriter` 生成索引。只需要单文件时用 `finish_single()`，超出容量后切换分片输出。

```bash
cargo test --locked -p kxed-web-site --lib
```

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
