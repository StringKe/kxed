# 通用工具与纯算法包（`kxed-utils`）

> 归属 [kxed](https://crates.io/crates/kxed) 生态：[官网](https://kxed.dev) | [代码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

`kxed-utils` 位于 Layer 0，不依赖 `tokio`、`axum`、`sea-orm` 或任何上层框架包，全部模块默认可用。

## 快速使用

通过 `kxed` 主包引入时直接访问 `kxed::utils::*`，按需开启 `utils-draw`；也可独立依赖 `kxed-utils`：

```toml
[dependencies]
kxed-utils = "0.0.19-alpha"
```

```rust
use kxed_utils::text::{sanitize_spreadsheet_cell, slugify};
use kxed_utils::time::{floor_bucket_secs, utc_day_range_secs};
use std::time::Duration;

assert_eq!(sanitize_spreadsheet_cell("=SUM(A1:A2)"), "'=SUM(A1:A2)");
assert_eq!(slugify("Hello, kxed 2026!"), "hello-kxed-2026");
assert_eq!(floor_bucket_secs(359, Duration::from_secs(300)), Some(300));
assert_eq!(utc_day_range_secs(86_400 + 123), (86_400, 172_800));
```

## 模块一览

| 模块 | 核心能力 |
| --- | --- |
| `codec` | Base64 / Base64Url、Hex、常量时间字节比对（`is_constant_time_eq`）、RFC 3986 URL 百分号编解码与严格解码（`decode_url_component_strict` / `is_well_formed_percent_encoded`）、`application/x-www-form-urlencoded` 解析（`parse_form_urlencoded` / `decode_form_component`） |
| `col` | 零开销切片、集合变换与 JSON 助手：`group_by`、`key_by`、`unique_by`、`pluck`、`partition_map`、`chunk_vec`、`json_get_path`、`json_deep_merge` |
| `crypto` | （`crypto` feature）最小对称密码学原语：安全随机、常量时间比对、SHA-256、HMAC-SHA256、HKDF-SHA256 与 AES-256-GCM |
| `draw` | （`draw` / `utils-draw` feature）拒绝采样无偏随机、Fisher-Yates 洗牌、不放回抽取与 blake3 commit-reveal 公开验证见证 |
| `fs` | 原子文件写入（`atomic_write`）：同目录唯一临时文件、`sync_all`、Unix 可选权限（如 `0o600`/`0o644`/`0o755`）、原子 `rename` 与失败自动清理 |
| `time` | 复用 `kxed-duration` 的时长编解码、UTC 日边界、时间分桶对齐、`BucketIter` 刻度序列与事件时钟纠偏 |
| `id` | 无锁 64 位时间有序数字 ID（`SnowflakeId`、`SnowflakeGenerator`、`SnowflakeConfig`、`next_id`/`next_id_i64`/`init_node_id`、按毫秒区间直查主键 `min_for_timestamp_ms`/`max_for_timestamp_ms`、防 JS 53 位精度丢失 `serde_string`/`serde_opt_string`） |
| `money` | 零 `f64` 多币种整数金额体系（`Money`、`Currency`、`MoneyError`，另经 `kxed::money::*` 顶层导出）：完整内置活跃 ISO 4217 标准币种（0/2/3 位小数）与常见稳定币（`USDT`/`USDC`），并支持合法自定义币种码（`Currency::custom`，`[A-Z0-9]{2,8}`，无专属符号保留 `<code> <amount>` 前缀），提供纯按位十进制解析、千分位格式化、同币种 checked 算术与 `i128` 安全汇总 |
| `text` | NFKC 规范化、Slug、零分配 HTML/XML 转义（`escape_html`/`escape_html_text`/`escape_html_attr`/`escape_xml`）、文件名清洗（`sanitize_filename`/`sanitize_filename_ascii`）、UTF-8 字符/字节边界截断、电子表格公式防注入、敏感字段脱敏与 URL / Host 规范化 |
| `algo` | 数量与字节分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶与有界 LRU 微缓存 |
| `retry` | 指数退避 + Full / Equal Jitter 纯函数计算、令牌桶纯状态机、错误可重试分类 trait |
| `net` | IPv4 / IPv6 CIDR 匹配与规范化（`CidrSet` / `parse_cidr_or_ip` / `matches_cidr`）、`is_private_ip`、`is_loopback_or_link_local`、`is_public_unicast`（含 IPv4-mapped / NAT64 / SIIT / 6to4 / Teredo / ISATAP 等 SSRF 绕过段拦截）、`is_loopback_host`、`is_non_public_host`、`strip_ipv6_brackets`、`format_host_port` 与来源前缀聚合 |
| `redact` | 结构化 JSON 路径脱敏器与有界日志摘要裁剪 |
| `url` | 全协议 RFC 3986 URL 解析与链式构建工具（`UrlBuilder`、`UrlError`、`default_port_for_scheme`，另经 `kxed::url::*` 顶层导出）：支持 `http`/`https`/`ws`/`wss`/`ftp`/`ftps`/`sftp`/`ssh`/`redis`/`rediss`/`postgres`/`mysql`/`file`、相对路径、IPv6 与 `{scheme}`/`{host}` 模板展开，内置密码脱敏（`Debug` / `to_redacted_string`）、默认端口省略、RFC 3986 精确百分号编解码与 CRLF 控制字符拦截 |

## 统一 64 位时间有序数字 ID（`SnowflakeId`）

- **kxed 统一主键与业务 ID 方案**：新建数据库主键、业务单号、站内信、上传对象 key、节点/实例标识统一推荐使用 63 位非负时间有序数字 ID `SnowflakeId(i64)`（直接经 `kxed::id::*` 或 `kxed::utils::id::*` 使用，零额外依赖、默认可用），不再推荐新建业务使用 UUID（UUIDv4 随机写导致 B-Tree 页分裂、排序与时间范围扫描差）。
- **位布局与性能**：`1 bit 符号位(0) | 41 bits 毫秒时间戳偏移（自 2025-01-01T00:00:00Z，可用 69.7 年）| 10 bits 节点 ID(0..=1023) | 12 bits 毫秒内序列号(0..=4095)`；单 `AtomicU64` 无锁 CAS 零 `Mutex` 争用，支持小幅时钟回拨（默认 <= 5ms）平滑推进逻辑时钟与大幅回拨安全兜底。
- **时间范围直查与防 JS 精度丢失**：`SnowflakeId::min_for_timestamp_ms` / `max_for_timestamp_ms` 可直接构造 `WHERE id BETWEEN min AND max` 聚簇主键时间范围查询；对外 JSON 响应配合 `#[serde(with = "kxed::id::serde_string")]`（或 `serde_opt_string`）输出十进制字符串且反序列化同时兼容字符串与数字，彻底避免 JavaScript `Number` 53 位精度丢失。
- **极少数底层协议边界**：仅底层强绑定 16 字节二进制线格式或加密随机性的内部句柄（如 `TaskId`、Mesh 握手加密 `nonce`、外部系统既有 UUID 审计列互操作）保留原格式。
