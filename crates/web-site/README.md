# kxed-web-site

为不同域名选择站点配置，生成页面元数据和静态资源响应。接入方式见 [HTTP 路由](../../docs/reference/HTTP.md)。

| 场景 | 模块 |
| --- | --- |
| 按主机名选择站点、读取捕获参数 | `site` 中的 `SitePolicy`、`HostCaptures` 和 `AppCtxSite` |
| 生成 HTML 元数据、OpenGraph 或 JSON-LD | `head` |
| 引用带指纹的静态文件 | `asset_manifest` |
| 返回 Web App Manifest 或 Service Worker | `pwa` |
| 控制爬虫访问并生成站点地图 | `seo`、`sitemap` |
| 根据弱 ETag 判断内容是否变化 | `etag` |

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
