# 按主机名挂载站点产物

[官方插件](README.md)

`SiteMountPlugin` 把对象存储里的静态站点产物按请求 `Host` 挂到 HTTP 兜底路由。应用自有路由优先匹配；其余请求按运行期注册表找到产物前缀与版本，按需拉取、校验并缓存后返回。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["site-mount"] }
```

站点挂载依赖[对象存储](OBJECT-STORE.md)插件，主包的 `site-mount` 特性会一并启用 `object-store`。在 `site_mount.toml` 配置本机缓存目录，对象存储仍由 `object_store.toml` 配置。

```toml
# config/site_mount.toml
cache_dir = "storage/site-cache"
```

注册 `ObjectStorePlugin` 与 `SiteMountPlugin`，把主机映射写进 `SiteMountRegistry`。下例把 `www.example.com` 指向对象存储键根 `websites/acme/r2026-12-19`。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::object_store::ObjectStorePlugin;
use kxed::plugins::site_mount::{
    SiteMountArtifact, SiteMountHtmlRequest, SiteMountPlugin, SiteMountRegistry,
};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let registry = SiteMountRegistry::new();
    registry.set(
        "www.example.com",
        SiteMountArtifact::new("websites/acme", "r2026-12-19")?,
    )?;
    let hook = |request: SiteMountHtmlRequest| async move {
        Ok::<String, AppErr>(request.html.replace("<!--ws:state-->", "{}"))
    };
    App::new()
        .plugin(ObjectStorePlugin::new())
        .plugin(
            SiteMountPlugin::new()
                .with_registry(registry)
                .with_html_hook(hook),
        )
        .run()
        .await
}
```

## 产物布局与清单

主机映射里的 `prefix` 与 `version` 拼成对象键根 `<prefix>/<version>`，其下放站点文件与 `release.json`。`SiteMountArtifact::new` 拒绝空值、首尾斜杠、空段、`.`、`..`、反斜杠与控制字符。

```json
{
  "files": {
    "index.html": "<64 位十六进制 sha256>",
    "assets/app-1a2b3c.js": "<64 位十六进制 sha256>",
    "404.html": "<64 位十六进制 sha256>"
  }
}
```

`files` 的键是相对产物根的路径，值为 64 位十六进制 sha256（大小写均可，比较时转小写）。清单缺少 `files`、路径或摘要不合法、或列出的对象不存在时，请求返回错误，不会回退到其他版本。只返回清单列出的文件；`404.html` 可选。

版本内容视为不可变：修改同一版本的产物需要同时更新 `release.json`，否则节点内存里缓存的清单仍是旧摘要。发布新内容请使用新的 `version`。

## 路由与响应

服务按请求 `Host`（缺失时用 URI authority）定位主机，忽略大小写、端口和末尾的点。未登记的主机名返回 404；配置了 `fallback_host` 且该主机已登记时改用它的产物。已下线的主机一律返回 410，不走兜底。主机之间按各自的键根隔离。

站点挂载是主路由的最内层兜底。应用路由和其他插件路由先匹配，都没命中才按主机出页。

与 `LivecellPlugin::with_hosts` 同时注册时，两者的注册顺序不影响结果。后台主机上的请求先交给 Livecell，Livecell 未命中的路径再回到应用路由与站点挂载；其他主机名跳过 Livecell，`/account`、`/_livecell` 等后台路径在这些主机上不可达。后台主机通常不在注册表里，配置了 `fallback_host` 时，后台主机上 Livecell 与应用都未命中的路径会落到兜底站点。主路由已有别的 fallback（如应用自行设置的兜底路由）时启动失败，并在错误里指出 `SiteMountPlugin`。

| 请求 | 匹配规则 |
| --- | --- |
| `/` | `index.html` |
| `/docs/` | 目录 `docs/` 下的 `index.html` |
| `/docs` | 先找 `docs`，不存在时再找目录 `docs/` 下的 `index.html` |
| 其他路径 | 先按精确相对路径找清单，再尝试追加 `/index.html` |
| 清单未命中 | 有 `404.html` 时返回它且状态码为 404；否则返回 404 `not_found` |

请求路径逐段百分号解码。解码后出现 `.`、`..`、斜杠、反斜杠、NUL、控制字符，或原始路径含空段、反斜杠时返回 400 `invalid_path`，不会读取对象存储。

响应只支持 `GET` 与 `HEAD`，其他方法返回 405 和 `Allow: GET, HEAD`。每个产物响应都带 `X-Content-Type-Options: nosniff`、`Accept-Ranges: bytes`、`ETag` 与 `Content-Length`。`ETag` 是用最终字节计算的完整 sha256，加双引号。`If-None-Match` 命中时返回 304。

| 路径 | `Cache-Control` | 说明 |
| --- | --- | --- |
| `assets/` 下 | `public, max-age=31536000, immutable` | 带哈希的资源，更新请换文件名 |
| 其余（含 HTML 与 404 页） | `no-cache` | 每次用 ETag 重新验证 |

`Range` 支持单段：有效范围返回 206 与 `Content-Range`，起点越界返回 416 与 `Content-Range: bytes */总长度`。多段、语法不合法或 `If-Range` 与强 ETag 不匹配时忽略 `Range` 并返回整段。`HEAD` 执行同样的匹配与钩子计算，只省略响应体。`Content-Type` 按扩展名给出 HTML、CSS、JavaScript、JSON、SVG、图片、字体、WASM、文本、PDF 与音视频类型，未知扩展名回退 `application/octet-stream`。

## 运行期注册表

`SiteMountRegistry` 可廉价克隆，克隆共用同一份映射。`SiteMountPlugin` 启动时把注册表放进 AppState，handler 里用 `ctx.site_mount()?`（`AppCtxSiteMount`）取得。

| 方法 | 行为 |
| --- | --- |
| `set(host, artifact)` | 登记或替换主机映射，立即对后续请求生效；对已下线主机调用即恢复上线 |
| `set_gone(host)` | 把主机标为已下线，后续请求返回 410 `site_mount_closed` |
| `is_gone(host)` | 主机是否已下线 |
| `remove(host)` | 删除登记（上线或已下线），返回原产物；已下线的返回 `None`。之后按未登记主机处理 |
| `get(host)` | 查询上线主机的产物，未登记或已下线返回 `None` |
| `hosts()` | 列出已登记主机，包含已下线的 |
| `set_fallback_host(Some(host))` | 设置未登记主机使用的兜底主机；传入 `None` 清除 |
| `fallback_host()` | 读取当前兜底主机 |

下线域名用 `set_gone`，访客和爬虫看到 410，知道页面已永久移除；只有确实要把域名交给兜底站点或让它变成未登记状态时才用 `remove`。下线状态和映射一样由应用持久化，节点启动时一并恢复。

切换版本就是调用 `set` 替换指针。新请求按新键根读取清单与缓存；旧版本的本机缓存仍在，切回旧版本时直接复用。应用负责持久化映射，例如把主机、前缀和版本存进业务表，在启动时和变更后调用注册表；框架不保存映射本身。

## HTML 占位钩子

`SiteMountPlugin::with_html_hook` 接收 `SiteMountHtmlHook` 实现，闭包会自动实现该 trait。每次返回 `.html` 或 `.htm` 文件前调用 `render`，包括 `404.html` 与 `HEAD` 请求；静态脚本、样式等资源不调用。

`SiteMountHtmlRequest` 提供规范化主机名 `host`（不含端口）、原始请求路径 `path`、请求头 `headers` 与 `html` 正文。返回替换后的 HTML，钩子报错时该次请求返回对应的 `AppErr`。不设置钩子时 HTML 原样输出。钩子的结果先重新计算 sha256、ETag 与 `Content-Length`，再按上述规则处理条件请求与 `Range`。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::site_mount::{SiteMountHtmlRequest, SiteMountPlugin};
use kxed_core::AppErr;
use kxed_plugins::site_mount::SiteMountRegistry;

fn plugin(registry: SiteMountRegistry) -> SiteMountPlugin {
    SiteMountPlugin::new()
        .with_registry(registry)
        .with_html_hook(|request: SiteMountHtmlRequest| async move {
            let state = format!("{{\"host\":\"{}\"}}", request.host);
            Ok::<String, AppErr>(request.html.replace("<!--ws:state-->", &state))
        })
}
```

## 缓存与校验

产物只从对象存储的默认盘读取，路径是 `ctx.object_store()` 指向的存储。第一次请求某个文件时拉取并写入本机缓存，路径为 `<cache_dir>/<sha256(键根)>/files/<相对路径>`。

- 读取缓存后按 `release.json` 的 sha256 复核。缓存文件被改动或截断时删除它，再从对象存储重新拉取。
- 拉取结果与清单不符时拒绝出页，返回 502 `invalid_checksum`，且不写入缓存。
- 写入缓存先写同目录临时文件再改名；缓存目录或写入失败只记告警，不阻断本次响应。
- 同一节点上同一文件的并发拉取由每文件异步锁合并。清单按键根缓存在进程内存里。

## 配置

| 配置键 | 默认值 | 含义 |
| --- | --- | --- |
| `site_mount.cache_dir` | `storage/site-cache` | 本机产物缓存目录，启动时创建，不能为空 |
| `site_mount.fallback_host` | 空 | 未登记主机名使用的兜底主机；空值表示直接返回 404 |

`SiteMountPlugin::with_cache_dir` 覆盖 `site_mount.cache_dir`；`with_registry` 注入预先创建的注册表；`with_html_hook` 设置 HTML 钩子。`config check` 与启动都校验缓存目录非空、兜底主机名合法。

## 多实例与集群

映射与缓存都在单个进程里，权威映射由应用保存。多实例部署时每个节点都要得到同一份映射：在节点启动时从业务库加载并调用 `set`，切换版本时先持久化映射，再通知各节点调用 `set`（例如经 `Mesh`、广播或周期性对账）。各节点独立切换，切换瞬间不同节点可能短暂返回不同版本。

对象存储正本必须跨节点共享，优先使用 S3 兼容存储。各节点的 `cache_dir` 可以是本机磁盘，也可以是共享盘；本机缓存目录是派生数据，重建后按需重新拉取即可。使用 `object_store.local` 时需确认所有节点看到同一目录，并按[对象存储多实例说明](OBJECT-STORE.md#多实例)处理进程内数据面判定。

## 错误码速查

| 错误情形 | HTTP 状态码与错误码 |
| --- | --- |
| 路径含 `..`、编码后的 `%2e%2e`、`%2f`、反斜杠、NUL 或空段 | 400 `invalid_path` |
| 未登记主机名且无兜底、找不到文件且无 `404.html`、Host 缺失 | 404 `not_found` |
| 主机已用 `set_gone` 下线 | 410 `site_mount_closed` |
| `release.json` 缺失、格式不合法，或清单列出的对象不存在 | 502 `invalid_release` |
| 拉取文件的 sha256 与清单不符 | 502 `invalid_checksum` |
| 非 `GET` 或 `HEAD` | 405，带 `Allow: GET, HEAD` |
| 其他对象存储故障 | 透传 `object_store_*` 状态码与错误码，见[对象存储](OBJECT-STORE.md#错误状态码映射) |

实现位于[站点挂载模块](../src/site_mount/mod.rs)，[站点挂载示例](../../../crates/kxed/examples/site-mount/README.md)可直接运行，测试见[站点挂载测试](../tests/site_mount/main.rs)。
