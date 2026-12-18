# 识别客户端设备

`ClientMetaPlugin` 在本机解析 User-Agent 和 Client Hints，识别系统、浏览器和设备型号。还要查询 [IP](IP.md) 时可启用 `client-meta`。

## 快速接入

`client-meta-device` 需要当前源码。下例假设应用与 `kxed` 仓库在同一父目录，路径和本地补丁见[源码接入](../../../docs/how-to/UPGRADING.md#在独立项目试用当前源码)。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = ["client-meta-device"] }
```

注册 `ClientMetaPlugin::new()` 后，可直接在原生路由 handler 中提取 `DeviceInfo` / `ClientHints`，或在 Procedure 中调用 `ctx.detect_headers(&headers)` / `ctx.detect_user_agent(ua)`：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::client_meta::{ClientHints, ClientMetaPlugin, DeviceInfo};
use kxed::prelude::*;

async fn device_profile(info: DeviceInfo, hints: ClientHints) -> String {
    format!(
        "kind={} os={:?} browser={:?} mobile={} has_hints={}",
        info.device_type.as_str(),
        info.os_name,
        info.browser_name,
        info.is_mobile,
        !hints.is_empty(),
    )
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct UserAgentInput {
    #[garde(length(min = 1))]
    pub ua: String,
}

#[query(name = "analytics.parse_ua", public)]
pub async fn parse_ua(ctx: &AppCtx, input: UserAgentInput) -> Result<String, AppErr> {
    let info = ctx.detect_user_agent(&input.ua)?;
    Ok(info.device_type.as_str().to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(ClientMetaPlugin::new())
        .routes(|router| {
            router.route("/api/device", get(device_profile));
        })
        .run()
        .await
}
```

## 解析请求头与更新规则

### User-Agent 与 Client Hints 融合识别

随着主流浏览器冻结 `User-Agent` 中的机型与系统小版本，优先使用 `detect_headers(&headers)`（或 Axum 提取器 `DeviceInfo`）同时融合 `User-Agent` 与 RFC 8941 结构化 `Sec-CH-UA*` 请求头：

- **提取的 Client Hints 字段**：`Sec-CH-UA`（品牌列表）、`Sec-CH-UA-Full-Version-List`（优先提供完整浏览器版本）、`Sec-CH-UA-Mobile`（`?1`/`?0` 移动态）、`Sec-CH-UA-Platform`、`Sec-CH-UA-Platform-Version` 与 `Sec-CH-UA-Model`（还原被冻结为 `K` 的 Android 真实机型）。
- **独立提取器**：`ClientHints` 实现了无失败的 `FromRequestParts`，即使未注册 `ClientMetaPlugin` 也可在 handler 中直接提取；`DeviceInfo` 提取器依赖已注册的 `ClientMetaPlugin`。
- **离线纯内存调用**：单测或批处理脚本可直接构造 `DeviceDetector::builtin()`，调用 `detect(ua, &hints)`、`detect_user_agent(ua)`、`reload_from_json(bytes)`、`snapshot_version()`、`rule_count()` 与 `clear_cache()`。

### 输出字段说明

`DeviceInfo` 标记为 `#[non_exhaustive]`，完整描述一次识别结果：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `device_type` | `DeviceKind` | 设备形态：`desktop`、`smartphone`、`tablet`、`bot`、`console`、`tv`、`wearable`、`unknown` |
| `brand` / `model` | `Option<String>` | 设备品牌（如 `Apple`、`Huawei`、`Xiaomi`、`OPPO`、`vivo`）与具体型号 |
| `os_name` / `os_version` | `Option<String>` | 操作系统名（如 `iOS`、`Android`、`HarmonyOS`、`Windows`、`macOS`）与版本 |
| `browser_name` / `browser_version` / `engine` | `Option<String>` | 浏览器名、完整或主版本号与排版引擎（如 `Blink`、`WebKit`、`Gecko`、`ArkWeb`） |
| `app_name` / `is_webview` | `Option<String>` / `bool` | 识别到的宿主 App（如 `WeChat`、`Alipay`、`Douyin`、`Xiaohongshu`、`Lark`）及内嵌 WebView 标记 |
| `is_bot` / `bot_name` | `bool` / `Option<String>` | 是否为爬虫、监控探针或自动化脚本及其名称 |
| `is_mobile` | `bool` | 是否为手机、平板或显式声明移动态的终端 |

### 区分预取、链接预览与普通访问

分析点击或归因时，`classify_traffic(ua, Some(&headers))` 返回 `DeviceTrafficClass`。已提取头值时可调用 `classify_traffic_headers(ua, purpose, sec_purpose)`。分类独立于设备型号识别，使用内置匹配规则。

| 优先级 | 条件 | `as_str()` |
| --- | --- | --- |
| 1 | `Purpose`、缺少它时的 `X-Purpose`，或 `Sec-Purpose` 含 `prefetch`、`prerender` 或完整值为 `preview` | `prefetch` |
| 2 | UA 命中广告抓取器规则 | `ad_crawler` |
| 3 | UA 命中链接预览规则或独立的 preview 单词 | `preview` |
| 4 | UA 命中其他机器人规则 | `bot` |
| 5 | 其余情况，包括无预取头且 UA 为空 | `human` |

使用 `is_automated()` 可把前四类从普通访问量中拆出。UA 和请求头都可由客户端提供，`is_human()` 只表示未识别为自动流量。权限、身份与转化结算仍应使用可核实的业务记录。参见[分类规则和用例](../src/client_meta/device/traffic.rs)。

### 外部规则快照与后台原子热更新

需要补充新机型时，提供 JSON 格式的 `RuleSnapshot`。本地文件写入 `client_meta.device.rules_path`。

1. 自动更新需启用 `client-meta-update`，注册 `HttpClientPlugin` 并填写 `client_meta.device.update.url`。
2. 定时请求带 `If-None-Match`。先检查大小和可选的 SHA-256，再解析 JSON、编译正则。单条正则及总数受 `MAX_REGEX_PATTERN_BYTES` 和 `MAX_TOTAL_RULES` 限制。
3. 全部成功后替换规则并清空缓存。下载、摘要或规则错误时继续使用旧版。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | ---: | --- |
| `client_meta.device.rules_path` | 空 | 可选外部 JSON 规则快照路径；未配置时仅用内置规则 |
| `client_meta.device.max_ua_bytes` | `1024` | 单条 UA 送入匹配前的截断字节上限，范围 `64..=16384` |
| `client_meta.device.cache_capacity` | `16384` | 进程内有界 LRU 缓存容量（以 UA 与 Client Hints 组合为键），`0` 为关闭，上限 `1000000` |
| `client_meta.device.builtin_fallback` | `true` | 加载外部规则后，外部规则未命中的维度是否回退内置默认规则 |
| `client_meta.device.update.url` | 空 | 远程规则快照下载地址（`SecretString`，日志与 `config show` 脱敏，须 `http://` 或 `https://`） |
| `client_meta.device.update.interval` | `24h` | 后台热更新轮询周期，范围 `10ms..=365d` |
| `client_meta.device.update.timeout` | `30s` | 单次拉取外部规则快照的 HTTP 超时，范围 `100ms..=5m` |
| `client_meta.device.update.sha256` | 空 | 可选 64 位十六进制 SHA-256 摘要，不匹配直接拒收 |
| `client_meta.device.update.max_rules_bytes` | `16777216`（16 MiB） | 单份外部规则快照允许的最大字节数，范围 `1024..=67108864`（64 MiB） |

## 错误码、多实例与 Prometheus 指标

- **错误码映射**：`DeviceError::InvalidRules` 映射为 422 `device_invalid_rules`；`DeviceError::DigestMismatch` 映射为 502 `device_digest_mismatch`；`DeviceError::RulesIo` 与 `DeviceError::UpdateFailed` 映射为 500 `device_rules_failed` / `device_update_failed`。
- 每个实例维护自己的规则和缓存。更新不一致时检查各节点的规则版本、ETag 和最近一次下载结果。

| 指标 | 类型与标签 | 含义 |
| --- | --- | --- |
| `kxed_device_lookup_total` | Counter（`outcome`） | 设备识别总次数（`matched` / `bot` / `unknown`） |
| `kxed_device_cache_hit_total` | Counter | LRU 缓存命中次数 |
| `kxed_device_cache_miss_total` | Counter | LRU 缓存未命中次数 |
| `kxed_device_rules_reload_total` | Counter（`outcome`） | 规则热更新与手动重载结果计数（`reloaded` / `not_modified` / `invalid` / `failed`） |
