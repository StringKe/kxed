# 通用工具与纯算法包（`kxed-utils`）

> 归属 [kxed](https://crates.io/crates/kxed) 生态：[官网](https://kxed.dev) | [代码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

`kxed-utils` 位于 Layer 0，不依赖 `tokio`、`axum`、`sea-orm` 或任何上层框架包。默认 `default = []` 只编译零运行时依赖的基础模块；压缩、密码学、RSA、时间有序 ID 与图算法按可选 feature 隔离，未启用时不引入对应依赖。

## 快速使用

通过 `kxed` 主包引入时直接访问 `kxed::utils::*`，按需开启主包特性 `utils-compression`、`utils-crypto`、`utils-crypto-rsa`、`utils-id`、`utils-algo-graph` 或一键开启 `utils-all`；独立依赖 `kxed-utils` 时按需开启对应子特性：

```toml
[dependencies]
kxed-utils = { version = "0.0.11-alpha", features = ["compression", "crypto", "id", "algo-graph"] }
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
| `crypto` | `crypto` + `crypto-rsa` / `utils-crypto` + `utils-crypto-rsa` | 安全随机字节、常量时间比对、BLAKE3 / SHA-256 / HMAC / HKDF、AES-256-GCM、AES-CBC 与 RSA-OAEP / PKCS1v15 |
| `time` | 默认 | 复用 `kxed-duration` 的时长编解码、UTC 日边界、时间分桶对齐、`BucketIter` 刻度序列与事件时钟纠偏 |
| `id` | `id` / `utils-id` | UUIDv7、ULID、URL 安全随机短码、Canonical JSON 确定性指纹 |
| `text` | 默认 | NFKC 规范化、Slug、UTF-8 字符边界截断、电子表格公式防注入、敏感字段脱敏与 URL / Host 规范化 |
| `algo` | 默认 + `algo-graph` / `utils-algo-graph` | 数量与字节分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶、有界 LRU 微缓存、并查集与 DAG 拓扑排序 |
| `retry` | 默认 | 指数退避 + Full / Equal Jitter 纯函数计算、令牌桶纯状态机、错误可重试分类 trait |
| `net` | 默认 | IPv4 / IPv6 CIDR 匹配、`is_private_ip`、`is_loopback_or_link_local`、`is_public_unicast` 与来源前缀聚合 |
| `redact` | 默认 | 结构化 JSON 路径脱敏器与有界日志摘要裁剪 |
