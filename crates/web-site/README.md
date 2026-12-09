# kxed-web-site

`kxed-web-site` 是 `kxed` 框架的独立站群与前端 Web 层 crate，承载：

- HTML `<head>`、OpenGraph、Twitter Card 与 JSON-LD 结构化数据（`head`）
- 多站点主机捕获与前置策略契约（`site`，含 `SitePolicy`、`HostCaptures` 与 `AppCtxSite`）
- 静态构建产物清单（`asset_manifest`）
- PWA manifest 与 Service Worker 响应（`pwa`）
- SEO `robots.txt`、`llms.txt` 与 `X-Robots-Tag` 中间件（`seo`）
- XML Sitemap 生成（`sitemap`）
- 弱 ETag 响应包装与条件请求校验（`etag`）

将其从 `kxed-core` 与 `kxed` 宿主中剥离，确保内核契约层保持零站群/SEO 污染，同时让 `kxed-plugins` 与 `kxed` 共享同一套站群 Web 原语。

- 官网与文档：<https://kxed.dev>
- 源代码仓库：<https://github.com/StringKe/kxed>
- 顶层 Facade 包：<https://crates.io/crates/kxed>
