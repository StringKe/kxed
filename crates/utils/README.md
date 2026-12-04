# 通用工具与纯算法包（`kxed-utils`）

> 归属 [kxed](https://crates.io/crates/kxed) 生态：[官网](https://kxed.dev) | [代码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

`kxed-utils` 位于 Layer 0，不依赖 `tokio`、`axum`、`sea-orm` 或任何上层框架包。默认 `default = []` 只编译零运行时依赖的基础模块；压缩、密码学、后量子密码、传统 RSA、时间有序 ID 与图算法按可选 feature 隔离，未启用时不引入对应依赖。

## 快速使用

通过 `kxed` 主包引入时直接访问 `kxed::utils::*`，按需开启主包特性 `utils-compression`、`utils-crypto`、`utils-crypto-pq`、`utils-crypto-rsa`、`utils-id`、`utils-algo-graph` 或一键开启 `utils-all`；独立依赖 `kxed-utils` 时按需开启对应子特性：

```toml
[dependencies]
kxed-utils = { version = "0.0.14-alpha", features = ["compression", "crypto", "id", "algo-graph"] }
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
| `codec` | 默认 + `compression` / `utils-compression` | Base64 / Base64Url、Hex、URL 百分号编解码；有界流式 Gzip / Deflate / Zstd 解压与压缩 |
| `crypto` | `crypto` + `crypto-pq` + `crypto-rsa` / `utils-crypto` + `utils-crypto-pq` + `utils-crypto-rsa` | 安全随机、常量时间比对、BLAKE3/SHA-256/384/512/HMAC/HKDF、AES-128/256-GCM、(X)ChaCha20-Poly1305、`LaravelCrypt`、Python `Fernet`、遗留 `legacy_` SHA-1/MD5、纯 Rust FIPS 203/204（ML-KEM-768、ML-DSA-65、`pq_seal`/`pq_open`）与传统 RSA（>= 2048 位） |
| `time` | 默认 | 复用 `kxed-duration` 的时长编解码、UTC 日边界、时间分桶对齐、`BucketIter` 刻度序列与事件时钟纠偏 |
| `id` | `id` / `utils-id` | UUIDv7、ULID、URL 安全随机短码、Canonical JSON 确定性指纹 |
| `text` | 默认 | NFKC 规范化、Slug、UTF-8 字符边界截断、电子表格公式防注入、敏感字段脱敏与 URL / Host 规范化 |
| `algo` | 默认 + `algo-graph` / `utils-algo-graph` | 数量与字节分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶、有界 LRU 微缓存、并查集与 DAG 拓扑排序 |
| `retry` | 默认 | 指数退避 + Full / Equal Jitter 纯函数计算、令牌桶纯状态机、错误可重试分类 trait |
| `net` | 默认 | IPv4 / IPv6 CIDR 匹配、`is_private_ip`、`is_loopback_or_link_local`、`is_public_unicast` 与来源前缀聚合 |
| `redact` | 默认 | 结构化 JSON 路径脱敏器与有界日志摘要裁剪 |

## 密码学安全护栏与后量子扩展

- **传统 RSA 护栏（`crypto-rsa`）**：`RsaPublicKey` 与 `RsaPrivateKey` 在生成及 PEM/DER 解析入口统一拒绝 `< 2048` 位弱密钥（返回 `CipherError::KeyTooWeak`）。RSA 仅作传统系统互操作兼容，加密优先 `encrypt_oaep_sha256` 而非 PKCS#1 v1.5，长期机密数据应改用对称或后量子混合加密。
- **纯 Rust 后量子原语（`crypto-pq` / `utils-crypto-pq`）**：零 C 工具链依赖，提供 NIST FIPS 203 `ML-KEM-768`（`MlKem768KeyPair`、`MlKem768EncapsulationKey`、`MlKem768DecapsulationKey`）、一键后量子信封 `pq_seal` / `pq_open`（ML-KEM-768 + BLAKE3 KDF + AES-256-GCM）及 NIST FIPS 204 `ML-DSA-65`（`MlDsa65KeyPair`、`MlDsa65VerifyingKey`、`MlDsa65Signature`），敏感密钥材料离开作用域自动 `Zeroize`。
- **跨生态兼容与遗留摘要（`crypto`）**：内置 `LaravelCrypt` / `LaravelCipher`（PHP `APP_KEY` 与 `base64({"iv","value","mac","tag"})` 协议兼容）、Python `Fernet`、AES-128/256-GCM、(X)ChaCha20-Poly1305、SHA-384/512 与 HKDF-SHA512；`legacy_sha1_*`、`legacy_hmac_sha1*` 与 `legacy_md5_*` 仅作 S3 `Content-MD5`、旧支付回调与 OAuth1/TOTP 互操作，严禁用于密码或新安全协议。
