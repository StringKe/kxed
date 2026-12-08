# 通用工具与纯算法包（`kxed-utils`）

> 归属 [kxed](https://crates.io/crates/kxed) 生态：[官网](https://kxed.dev) | [代码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

`kxed-utils` 位于 Layer 0，不依赖 `tokio`、`axum`、`sea-orm` 或任何上层框架包。默认 `default = []` 只编译零运行时依赖的基础模块；压缩、密码学、后量子密码、传统 RSA、时间有序 ID 与图算法按可选 feature 隔离，未启用时不引入对应依赖。

## 快速使用

通过 `kxed` 主包引入时直接访问 `kxed::utils::*`，按需开启主包特性 `utils-compression`、`utils-crypto`、`utils-crypto-pq`、`utils-crypto-rsa`、`utils-id`、`utils-algo-graph` 或一键开启 `utils-all`；独立依赖 `kxed-utils` 时按需开启对应子特性：

```toml
[dependencies]
kxed-utils = { version = "0.0.19-alpha", features = ["compression", "crypto", "id", "algo-graph"] }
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

## 模块与特性一览

| 模块 | 子包 feature / 主包 feature | 核心能力 |
| --- | --- | --- |
| `codec` | 默认 + `compression` / `utils-compression` | Base64 / Base64Url、Hex、常量时间字节比对（`is_constant_time_eq`）、RFC 3986 URL 百分号编解码与严格解码（`decode_url_component_strict` / `is_well_formed_percent_encoded`）、`application/x-www-form-urlencoded` 解析（`parse_form_urlencoded` / `decode_form_component`）；有界流式 Gzip / Deflate / Zstd 解压与压缩 |
| `col` | 默认 | 零开销切片、集合变换与 JSON 助手：`group_by`、`key_by`、`unique_by`、`pluck`、`partition_map`、`chunk_vec`、`json_get_path`、`json_deep_merge` |
| `crypto` | `crypto` + `crypto-pq` + `crypto-rsa` / `utils-crypto` + `utils-crypto-pq` + `utils-crypto-rsa` | 安全随机、常量时间比对、BLAKE3/SHA-256/384/512/HMAC/HKDF、AES-128/256-GCM、(X)ChaCha20-Poly1305、`LaravelCrypt`、Python `Fernet`、遗留 `legacy_` SHA-1/MD5、纯 Rust FIPS 203/204（ML-KEM-768、ML-DSA-65、`pq_seal`/`pq_open`）与传统 RSA（>= 2048 位） |
| `fs` | 默认 | 原子文件写入（`atomic_write`）：同目录唯一临时文件、`sync_all`、Unix 可选权限（如 `0o600`/`0o644`/`0o755`）、原子 `rename` 与失败自动清理 |
| `time` | 默认 | 复用 `kxed-duration` 的时长编解码、UTC 日边界、时间分桶对齐、`BucketIter` 刻度序列与事件时钟纠偏 |
| `id` | 默认 + `id` / `utils-id` | 默认内置无锁 64 位时间有序数字 ID（`SnowflakeId`、`SnowflakeGenerator`、`SnowflakeConfig`、`next_id`/`next_id_i64`/`init_node_id`、按毫秒区间直查主键 `min_for_timestamp_ms`/`max_for_timestamp_ms`、防 JS 53 位精度丢失 `serde_string`/`serde_opt_string`）；开启 `id` feature 额外提供传统互操作兼容（UUIDv7、ULID、随机短码、Canonical JSON 指纹） |
| `money` | 默认 | 零 `f64` 多币种整数金额体系（`Money`、`Currency`、`MoneyError`，另经 `kxed::money::*` 顶层导出）：完整内置活跃 ISO 4217 标准币种（0/2/3 位小数）与常见稳定币（`USDT`/`USDC`），并支持合法自定义币种码（`Currency::custom`，`[A-Z0-9]{2,8}`，无专属符号保留 `<code> <amount>` 前缀），提供纯按位十进制解析、千分位格式化、同币种 checked 算术与 `i128` 安全汇总 |
| `text` | 默认 | NFKC 规范化、Slug、高频大小写转换（`to_snake_case`/`to_kebab_case`/`to_camel_case`/`to_pascal_case`/`to_title_case`）与切片/匹配原语（`join_non_empty`/`after`/`before`/`between`/`starts_with_any`/`ends_with_any`）、零分配 HTML/XML 转义（`escape_html`/`escape_html_text`/`escape_html_attr`/`escape_xml`）、文件名清洗（`sanitize_filename`/`sanitize_filename_ascii`）、UTF-8 字符/字节边界截断、电子表格公式防注入、敏感字段脱敏与 URL / Host 规范化 |
| `algo` | 默认 + `algo-graph` / `utils-algo-graph` | 数量与字节分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶、有界 LRU 微缓存、并查集与 DAG 拓扑排序 |
| `retry` | 默认 | 指数退避 + Full / Equal Jitter 纯函数计算、令牌桶纯状态机、错误可重试分类 trait |
| `net` | 默认 | IPv4 / IPv6 CIDR 匹配与规范化（`CidrSet` / `parse_cidr_or_ip` / `matches_cidr`）、`is_private_ip`、`is_loopback_or_link_local`、`is_public_unicast`（含 IPv4-mapped / NAT64 / SIIT / 6to4 / Teredo / ISATAP 等 SSRF 绕过段拦截）、`is_loopback_host`、`is_non_public_host`、`strip_ipv6_brackets`、`format_host_port` 与来源前缀聚合 |
| `redact` | 默认 | 结构化 JSON 路径脱敏器与有界日志摘要裁剪 |
| `url` | 默认 | 全协议 RFC 3986 URL 解析与链式构建工具（`UrlBuilder`、`UrlError`、`default_port_for_scheme`，另经 `kxed::url::*` 顶层导出）：支持 `http`/`https`/`ws`/`wss`/`ftp`/`ftps`/`sftp`/`ssh`/`redis`/`rediss`/`postgres`/`mysql`/`file`、相对路径、IPv6 与 `{scheme}`/`{host}` 模板展开，内置密码脱敏（`Debug` / `to_redacted_string`）、默认端口省略、RFC 3986 精确百分号编解码与 CRLF 控制字符拦截 |

## 统一 64 位时间有序数字 ID（`SnowflakeId`）

- **kxed 统一主键与业务 ID 方案**：新建数据库主键、业务单号、站内信、上传对象 key、节点/实例标识统一推荐使用 63 位非负时间有序数字 ID `SnowflakeId(i64)`（直接经 `kxed::id::*` 或 `kxed::utils::id::*` 使用，零额外依赖、默认可用），不再推荐新建业务使用 UUID（UUIDv4 随机写导致 B-Tree 页分裂、排序与时间范围扫描差）。
- **位布局与性能**：`1 bit 符号位(0) | 41 bits 毫秒时间戳偏移（自 2025-01-01T00:00:00Z，可用 69.7 年）| 10 bits 节点 ID(0..=1023) | 12 bits 毫秒内序列号(0..=4095)`；单 `AtomicU64` 无锁 CAS 零 `Mutex` 争用，支持小幅时钟回拨（默认 <= 5ms）平滑推进逻辑时钟与大幅回拨安全兜底。
- **时间范围直查与防 JS 精度丢失**：`SnowflakeId::min_for_timestamp_ms` / `max_for_timestamp_ms` 可直接构造 `WHERE id BETWEEN min AND max` 聚簇主键时间范围查询；对外 JSON 响应配合 `#[serde(with = "kxed::id::serde_string")]`（或 `serde_opt_string`）输出十进制字符串且反序列化同时兼容字符串与数字，彻底避免 JavaScript `Number` 53 位精度丢失。
- **极少数底层协议边界**：仅底层强绑定 16 字节二进制线格式或加密随机性的内部句柄（如 `TaskId`、Mesh 握手加密 `nonce`、外部系统既有 UUID 审计列互操作）保留原格式。

## 密码学安全护栏与后量子扩展

- **传统 RSA 护栏（`crypto-rsa`）**：`RsaPublicKey` 与 `RsaPrivateKey` 在生成及 PEM/DER 解析入口统一拒绝 `< 2048` 位弱密钥（返回 `CipherError::KeyTooWeak`）。RSA 仅作传统系统互操作兼容，加密优先 `encrypt_oaep_sha256` 而非 PKCS#1 v1.5，长期机密数据应改用对称或后量子混合加密。
- **纯 Rust 后量子原语（`crypto-pq` / `utils-crypto-pq`）**：零 C 工具链依赖，提供 NIST FIPS 203 `ML-KEM-768`（`MlKem768KeyPair`、`MlKem768EncapsulationKey`、`MlKem768DecapsulationKey`）、一键后量子信封 `pq_seal` / `pq_open`（ML-KEM-768 + BLAKE3 KDF + AES-256-GCM）及 NIST FIPS 204 `ML-DSA-65`（`MlDsa65KeyPair`、`MlDsa65VerifyingKey`、`MlDsa65Signature`），敏感密钥材料离开作用域自动 `Zeroize`。
- **跨生态兼容与遗留摘要（`crypto`）**：内置 `LaravelCrypt` / `LaravelCipher`（PHP `APP_KEY` 与 `base64({"iv","value","mac","tag"})` 协议兼容）、Python `Fernet`、AES-128/256-GCM、(X)ChaCha20-Poly1305、SHA-384/512 与 HKDF-SHA512；`legacy_sha1_*`、`legacy_hmac_sha1*` 与 `legacy_md5_*` 仅作 S3 `Content-MD5`、旧支付回调与 OAuth1/TOTP 互操作，严禁用于密码或新安全协议。
