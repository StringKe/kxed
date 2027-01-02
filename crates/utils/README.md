# kxed-utils

提供 ID、金额、编解码和集合操作。可独立使用，无需启动异步运行时。

## 快速使用

通过 `kxed` 主包引入时直接访问 `kxed::utils::*`，按需开启 `utils-crypto` 或 `utils-draw`；也可独立依赖 `kxed-utils`：

```toml
[dependencies]
kxed-utils = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
```

```rust
use kxed_utils::text::{sanitize_spreadsheet_cell, slugify};
use kxed_utils::time::{floor_bucket_secs, start_of_utc_day_secs};
use std::time::Duration;

assert_eq!(sanitize_spreadsheet_cell("=SUM(A1:A2)"), "'=SUM(A1:A2)");
assert_eq!(slugify("Hello, kxed 2026!"), "hello-kxed-2026");
assert_eq!(floor_bucket_secs(359, Duration::from_secs(300)), Some(300));
assert_eq!(start_of_utc_day_secs(86_400 + 123), 86_400);
```

## 模块一览

| 模块 | 核心能力 |
| --- | --- |
| `codec` | Base64 / Base64Url、Hex、常量时间字节比对（`is_constant_time_eq`）、RFC 3986 URL 百分号编解码与严格解码（`decode_url_component_strict` / `is_well_formed_percent_encoded`）、`application/x-www-form-urlencoded` 解析（`parse_form_urlencoded` / `decode_form_component`）与防 zip-bomb 有界流式解压（`gunzip_bounded` / `inflate_bounded` / `CompressionError`） |
| `col` | JSON 递归深度合并助手（`json_deep_merge`） |
| `head` | 通过 `PageHead` 组合标题、canonical、备用语言、预加载、Open Graph、Twitter Card 和 JSON-LD，见[页面元数据](../../docs/reference/HTTP.md) |
| `log_gate` | 用 `LogWindow` 限制同类日志频率，`KeyedLogWindow` 按键独立计数。放行时返回上个窗口中被抑制的条数 |
| `sync` | 统一的同步原语和锁操作，供需要共享进程内状态的组件使用 |
| `crypto` | （`crypto` / `utils-crypto` feature）最小对称密码学原语：安全随机、常量时间比对、单次与流式 SHA-256（`Sha256Hasher`）、HMAC-SHA256、HKDF-SHA256 与 AES-256-GCM |
| `draw` | （`draw` / `utils-draw` feature）拒绝采样无偏随机、Fisher-Yates 洗牌、不放回抽取与 blake3 commit-reveal 公开验证见证 |
| `fs` | 用 `atomic_write` 一次写入，或用 `PendingRename` 按块写入后[原子替换单个文件](#原子替换单个文件) |
| `time` | 复用 `kxed-duration` 的时长编解码、UTC 日边界、秒级分桶对齐、IANA 业务日切分（`BusinessDay`）、RFC 9110 HTTP-date（`format_http_date` / `format_http_date_unix_secs` / `parse_http_date`）、微秒截断、Unix 秒/微秒与 RFC 3339 严格/宽松互转 |
| `id` | 无锁 64 位时间有序数字 ID（`SnowflakeId`、`SnowflakeGenerator`、`SnowflakeConfig`、`next_id`/`next_id_i64`/`init_node_id`、按毫秒区间直查主键 `min_for_timestamp_ms`/`max_for_timestamp_ms`）、URL 友好编码与反枚举混淆（`IdObfuscator`、`RadixCodec`、`SqidCodec`、`PrefixedId`、`IdFormat`，支持 Base36/Base62/Crockford Base32/Base58/Sqids）、规则短码生成器（`ShortCodeGenerator`、`ShortCodeOptions`、`random_short_code`）与防 JS 精度丢失及短码序列化模块（`serde_string`、`serde_obfuscated_base36`、`serde_sqid` 等） |
| `money` | 零 `f64` 多币种整数金额体系（`Money`、`Currency`、`MoneyError`，另经 `kxed::money::*` 顶层导出）：完整内置活跃 ISO 4217 标准币种（0/2/3 位小数）与常见稳定币（`USDT`/`USDC`），并支持合法自定义币种码（`Currency::custom`，`[A-Z0-9]{2,8}`，无专属符号保留 `<code> <amount>` 前缀），提供纯按位十进制解析、千分位格式化、同币种 checked 算术与 `i128` 安全汇总。账本精度与缺省值不同时（如 6 位记账的 `USDT`），启动时调 `Currency::register_decimals` 声明，见[账本的小数位](../livecell/docs/SDUI-DISPLAY.md#账本的小数位) |
| `text` | NFKC 规范化、Slug、零分配 HTML/XML 转义（`escape_html`/`escape_html_text`/`escape_html_attr`/`escape_xml`）、文件名清洗（`sanitize_filename`/`sanitize_filename_ascii`）、UTF-8 字符/字节边界截断、电子表格公式防注入、敏感字段脱敏与 URL / Host 规范化 |
| `algo` | 数量与字节分批、键值映射确定性 Diff、HRW 一致性哈希、稳定分桶与有界 LRU 微缓存 |
| `retry` | 指数退避 + Full / Equal Jitter 纯函数计算、令牌桶纯状态机、错误可重试分类 trait |
| `net` | IPv4 / IPv6 CIDR 匹配与规范化（`CidrSet` / `parse_cidr_or_ip` / `matches_cidr`）、`is_private_ip`、`is_loopback_or_link_local`、`is_public_unicast`（含 IPv4-mapped / NAT64 / SIIT / 6to4 / Teredo / ISATAP 等 SSRF 绕过段拦截）、`is_loopback_host`、`is_non_public_host`、`strip_ipv6_brackets`、`format_host_port` 与来源前缀聚合 |
| `redact` | HTTP 请求头/响应头凭据与内嵌 URL 凭据脱敏 |
| `url` | 全协议 RFC 3986 URL 解析与链式构建工具（`UrlBuilder`、`UrlError`、`default_port_for_scheme`，另经 `kxed::url::*` 顶层导出）：支持 `http`/`https`/`ws`/`wss`/`ftp`/`ftps`/`sftp`/`ssh`/`redis`/`rediss`/`postgres`/`mysql`/`file`、相对路径、IPv6 与 `{scheme}`/`{host}` 模板展开，内置密码脱敏（`Debug` / `to_redacted_string`）、默认端口省略、RFC 3986 精确百分号编解码与 CRLF 控制字符拦截 |

## 统一 64 位时间有序数字 ID（`SnowflakeId`）

### 生成与部署

`SnowflakeId` 用非负 `i64` 存储。符号位固定为 0，后面依次是 41 位毫秒偏移、10 位节点编号和 12 位毫秒内序列。默认起点为 `2025-01-01T00:00:00Z`。单个生成器可保持递增，跨进程需要单独分配节点编号。

1. 在首次调用 `next_id()` 或 `next_id_i64()` 前，用 `init_node_id(node_id)` 为每个并行进程指定唯一的 `0..=1023` 编号。多实例部署可改用环境变量注入：`KXED_SNOWFLAKE_NODE_ID_BASE` 为作业独占的基址，`KXED_SNOWFLAKE_NODE_ID_OFFSET` 为实例序号（Nomad 可用 `${NOMAD_ALLOC_INDEX}`），节点编号取两者之和，基址与偏移非法或越界时在首次生成 ID 处报错。两者都未配置时按主机名和进程 ID 推导，可能发生碰撞。重复指定相同编号会成功，改成其他编号返回 `NodeIdAlreadyInitialized`。
2. 需要隔离配置或测试时钟时，用 `SnowflakeConfig::new` 和 `SnowflakeGenerator::new` 或 `with_clock`。`try_next_id` 在时钟回拨超过容忍值（默认 5 毫秒）时返回 `ClockMovedBackwards`。`next_id` 改用逻辑时钟继续推进，因此 ID 中的时间可能与系统时刻有偏差。
3. 以 `min_for_timestamp_ms` 和 `max_for_timestamp_ms` 构造包含指定毫秒的主键范围。自定义起点时改用对应的 `*_with_epoch` 版本。需要严格按业务发生时间筛选时仍保留独立时间字段。

### 对外标识与短码

`SnowflakeId` 默认序列化为整数。浏览器使用 `Number` 可能损失精度。对外 JSON 字段可加 `#[serde(with = "kxed::id::serde_string")]`，可空字段用 `serde_opt_string`。独立依赖本包时把路径换成 `kxed_utils::id`。

| 需求 | 入口和约束 |
| --- | --- |
| 单个整数换进制 | `RadixCodec` 支持 Base36、Base62、Crockford32、Base58 等字母表。也可直接用 `SnowflakeId::to_base36` 和 `from_base36` |
| 一个短标识携带多个整数 | `SqidCodec::encode_many` 与 `decode_many` 成对使用。自定义字母表、最小长度和禁用词后，读写双方要保持相同配置 |
| 区分用户和订单标识 | `PrefixedIdCodec::new("usr")` 配合 `encode`、`decode` 检查前缀。可选 `with_radix` 或 `with_sqid` |
| 减少连续 ID 的相似前缀 | `IdObfuscator` 对 2 至 64 位整数做可逆变换，默认种子固定。混淆后仍需按当前用户验证访问权限 |
| 临时随机短码 | `ShortCodeOptions` 默认 8 位，使用 `NoLookalike` 字母表。`random_short_code(length)` 的默认允许范围是 6 至 32 位。需要唯一时由业务存储检查冲突并重新生成 |

已有协议规定的 `TaskId`、随机 nonce 和 UUID 审计列继续使用各自约定的类型。标识格式改变时要保留旧值的解析方法，避免历史链接失效。

## 业务日与文件处理

`BusinessDay::parse("Asia/Dubai")?` 选择 IANA 时区。`day_bounds_unix` 接收 Unix 秒，`date_bounds_unix` 接收 `YYYY-MM-DD`。两者返回左闭右开的 `[当日零点, 次日零点)` 范围。`end_of_date_unix` 是次日开始时间，查询时用 `< end`。在使用夏令时的地区，业务日可能只有 23 小时或长达 25 小时。

解压前按业务可接受的输出大小设置 `max_bytes`。`gunzip_bounded` 只接受单成员 GZIP，`inflate_bounded` 接受原始 DEFLATE。超限返回 `CompressionError::LimitExceeded`，损坏数据或尾部多余字节返回 `InvalidData`。需要同时计算内容摘要时，开启 `crypto`，逐块调用 `Sha256Hasher::update`，最后用 `finalize_hex` 取结果。`finalize_hex_reset` 可继续处理下一个文件。

## 原子替换单个文件

先创建由应用管理的目录。临时文件与目标位于同一目录，写入期间不要移动目录或替换临时文件。同步调用 `kxed_utils::fs::atomic_write(path, bytes, mode)` 会在重命名前执行 `sync_all`。Unix 下可用 `Some(0o600)` 指定权限。

需要把文件交给编码器时，用 `PendingRename::create(path, mode)` 取得 `File` 和提交凭证。编码成功后，刷新缓冲区、按需同步、关闭文件，再调用凭证的 `commit()`。放弃写入时，调用 `abort()` 检查清理结果。

异步应用可用主包的 `kxed::fs::AtomicFile::create(path).await?`。逐块调用 `write_all(chunk).await?`，最后调用 `commit(durability).await?`。`Durability::Flush` 等待所有写入完成，`Durability::SyncAll` 额外同步文件内容和元数据。一次写入可直接调用 `kxed::fs::atomic_write(path, bytes, durability).await?`。

异步写入失败或被取消后，该写入器无法提交。主动中止用 `abort().await?`。未提交就丢弃时会尝试清理临时文件。进程崩溃或权限变化可能留下临时文件。提交不负责同步父目录，多个文件须分别提交。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
