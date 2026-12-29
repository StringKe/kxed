# 按 IP 查询国家和自治系统

[官方插件](README.md)

`ClientMetaPlugin` 读取本地 MaxMind DB（`.mmdb`）。用 `IpInfo` 获取客户端归属地，用 `require_country` 限制可访问路由的国家。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["client-meta-ip", "security"] }
```

在 `config` 目录的 `client_meta.toml` 中指定本地 `.mmdb` 文件路径。

```toml
# config/client_meta.toml
[ip]
database = "data/GeoLite2-City.mmdb"
```

在应用中注册 `ClientMetaPlugin::new()`，即可在业务 Procedure 中查询任意 IP，或在路由上挂载国家白名单门禁：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::client_meta::{require_country, ClientMetaPlugin, IpInfo};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[query(name = "geo.current", public, get = "/api/geo")]
pub async fn current_geo(ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    let Some(ip) = ctx.client_ip() else {
        return Ok(None);
    };
    Ok(ctx.ip_info(ip)?.and_then(|info| info.country))
}

async fn region_banner(info: IpInfo) -> String {
    info.region.unwrap_or_else(|| "global".to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(ClientMetaPlugin::new())
        .routes(|router| {
            router.route("/banner", get(region_banner));
            router.group("/in-only", |g| {
                g.layer(require_country(&["IN"]));
                g.route("/promo", get(|| async { "eligible" }));
            });
        })
        .run()
        .await
}
```

## 查询地址和限制访问

直接依赖 `kxed-core` 和 `kxed-plugins` 的 crate 这样写：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::http::{Router, get};
use kxed_core::{AppCtx, AppErr, ClientIp};
use kxed_plugins::client_meta::{require_country, AppCtxIp, IpInfo};

async fn welcome(ctx: AppCtx, ClientIp(ip): ClientIp) -> Result<String, AppErr> {
    let country = ctx.ip_info(ip)?.and_then(|info| info.country);
    Ok(country.unwrap_or_else(|| "unknown".to_owned()))
}

async fn region(info: IpInfo) -> String {
    info.region.unwrap_or_default()
}

async fn known(info: Option<IpInfo>) -> &'static str {
    if info.is_some() { "listed" } else { "not in the database" }
}

fn routes() -> Router {
    Router::new()
        .route("/welcome", get(welcome))
        .route("/region", get(region))
        .route("/known", get(known))
        .route("/event/join", get(|| async { "joined" }).layer(require_country(&["IN"])))
}
```

### 查询字段与提取规则

兼容 MaxMind GeoLite2 / GeoIP2 与 DB-IP Lite 的标准字段结构（各字段是否有值取决于所载入的 `.mmdb` 库种类）：

| `IpInfo` 字段 | 含义 | 支持该字段的库类型 |
| --- | --- | --- |
| `country` | 大写两位国家代码（ISO 3166-1 alpha-2，如 `"IN"`、`"US"`，取所在地 `country.iso_code`） | Country、City、Enterprise |
| `region` | 一级行政区代码（ISO 3166-2 子代码，如 `"KA"`，取 `subdivisions[0]`） | City、Enterprise |
| `asn` | 自治系统编号（`u32`） | ASN、ISP、Enterprise |

- **方法与提取器差异**：`ctx.ip_info(ip)?` 在内网或未收录网段返回 `Ok(None)`（IPv4-mapped IPv6 自动按内嵌 IPv4 查询，记录损坏返 500 `ip_lookup_failed`）；handler 参数 `IpInfo` 自动读取 `ClientIp`（配合 `SecurityPlugin` 还原代理后真实客户端 IP），未收录时返回全 `None` 的 `IpInfo`，需区分是否收录时提取 `Option<IpInfo>`。
- **国家门禁 `require_country(&["IN", "SG"])`**：忽略大小写比对两位 ASCII 国家码，不在白名单内或查不到国家统一返回 403 `ip_country_denied`。

### 可信 CDN 已经提供国家与 ASN

`IpInfo` 提取器和 `ctx.ip_info(ip)` 按客户端地址查询本地数据库。仅在入口只接受受信任反向代理的流量，并由代理覆盖客户端同名请求头时，再显式调用 `ctx.ip_info_with_edge_headers(&headers, Some(ip))`。该方法不会自行验证请求头来源。

| 来源 | 国家 | 地区 | 自治系统 |
| --- | --- | --- | --- |
| Cloudflare | `CF-IPCountry` | 优先 `CF-Region-Code`，其次 `CF-Region` | `CF-ASN` |
| CloudFront | `CloudFront-Viewer-Country` | `CloudFront-Viewer-Country-Region` | `CloudFront-Viewer-ASN` |

`parse_edge_geo_headers` 返回地理字段和 `EdgeGeoOrigin`。只要有一个有效的 Cloudflare 字段就采用该组。没有时才看 CloudFront。占位国家码 `XX` 和 `T1` 不算有效国家。

`resolve_ip_info_with_edge_headers(&headers, db, ip)` 可以从 MMDB 补全缺失字段。已有字段保持不变。缺少数据库或 IP 时，只返回请求头中有效的内容。两边都没有记录则返回 `None`。可对照[解析与合并用例](../src/client_meta/ip/edge_headers.rs)。

### 自动更新地址库

启用 `client-meta-update` 并注册 `HttpClientPlugin`。下载地址应直接返回解压后的 `.mmdb` 文件，上限 16 MiB。后台先校验临时文件的搜索树，再替换地址库。失败时记录告警并沿用旧文件。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | --- | --- |
| `client_meta.ip.database` | 空 | 启动前已存在的本地 `.mmdb` 文件路径。只开 `client-meta-ip` 时必填。同时开 `client-meta-device` 且没设 `update.url` 时可以留空，此时不查 IP，`ctx.ip_info` 返回 `state_not_registered` |
| `client_meta.ip.update.url` | 空 | 为空不开启热更新；非空为 `.mmdb` 下载 URL，须以 `http://` 或 `https://` 开头（按密钥脱敏，不在 `config show` 或错误中回显） |
| `client_meta.ip.update.interval` | `24h` | 两次热更新下载之间的等待间隔，范围 `10ms..=365d` |

## 多实例与测试说明

- **多实例独立加载**：每个实例在内存中各持一份地址库，内存占用约等于文件大小。同一台机器上的多个实例共用一个路径并开启热更新时，各自先写独立的临时文件再原子 `rename`，不会互相破坏。上游限制下载频次时，用内网对象存储或镜像站统一分发。
- 用[测试地址库](../tests/ip/data/README.md)和 `ConfigLoader::testing().with_override("client_meta.ip.database", path)` 验证查询结果。
