# kxed-fuzz

本工作区基于 libFuzzer 对 kxed 所有接收不可信外部字节的解码与校验入口执行覆盖引导模糊测试，统一通过 `cargo xtask fuzz <subcommand>` 管理与运行。本目录使用 `rust-toolchain.toml` 固定的 nightly 工具链，`Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生。

| 安全域 | 覆盖的 fuzz target |
| --- | --- |
| 跨节点通信 | Fabric 帧与 Noise 握手、gossip 加密报文、Task 与 Resident 跨节点 wire、`dispatch_envelope`、`presence_peer_frame`、业务 CBOR（`task_payload`、`resident_payload`、`event_payload`）、`app_err_wire`、`node_stat` |
| 存储与外部读回 | Task 存储记录、`session_record`、`auth_stored_session`、`config_credentials`、`search_engine_reply` |
| HTTP 与鉴权入口 | `http_host`、`canonical_path`、`forwarded_headers`、`forwarded_chain`、`maintenance_bypass`、`local_return_path`、`auth_jwt_claims`、`app_signed_token`、`webhook_signature` |
| 连接、文件与查询 | 业务 TCP 切帧、`grpc_message_limit`、`object_range_header`、`object_image_variant`、`channel_request`、`task_cron_and_ids`、`seaorm_keyset_cursor`、`search_filter_literal` |
| Livecell、SDUI 与 Fly | `livecell_relay_markup`、`fly_account_form`、`fly_record_key`、`fly_return_to`、`fly_import_csv`、`sdui_markdown`、`sdui_rich_text`、`sdui_notification_payload`、`sdui_table_cursor`、`fly_table_cursor` |

## 命令

| 命令 | 作用 |
| --- | --- |
| `cargo xtask fuzz list` | 列出全部已登记的 fuzz target |
| `cargo xtask fuzz check` | 核对锁文件与根锁一致、代码格式合规，并在 nightly 下编译检查全部 target 与测试 |
| `cargo xtask fuzz run --seconds 60` | 校验写出初始种子、回放回归样本后并发运行全部 target（可用 `--target <name>` 指定单个） |
| `cargo xtask fuzz replay` | 逐个回放 `regressions/<target>/` 下归档的历史崩溃与边界样本 |
| `cargo xtask fuzz cmin --target <name>` | 最小化指定 target 的语料库 |
| `cargo xtask fuzz lock` | 修改 `Cargo.toml` 或根锁后重新从根锁派生 `fuzz/Cargo.lock` |

运行 `run`、`replay` 与 `cmin` 需预先执行 `cargo install cargo-fuzz --version 0.13.2 --locked`；运行期产生的 `corpus/`、`artifacts/` 与 `logs/` 不纳入版本控制。

## 结构

- 目标注册：`src/lib.rs` 的 `TARGETS` 统一登记全部目标，`fuzz_targets/<name>.rs` 为对应的 libFuzzer 入口。
- 长度与字典：单输入最大长度在 `Cargo.toml` 的 `[package.metadata.kxed-fuzz.max-len]` 配置（默认 4096），同名字典放在 `dict/<target>.dict`。
- 桥接与种子校验：私有解码器通过各 crate 的 `fuzz` 特性暴露 `fuzz_entry`；`tests/seeds.rs` 强制校验每个 target 至少包含一个可成功解码的初始种子。

## 不变式

### 1. 节点间协议与密码学不变式

| 被测对象 | 核心断言不变式 |
| --- | --- |
| 变长与定长编解码 | postcard（允许冗长 varint）与 CBOR（拒绝尾随字节与不定长 bignum）解码成功后，首次重编码即幂等且再解出同值；定长协议（Fabric `Hello`、gossip KV）直接逐字节相等 |
| 信封、路由与统计 | `dispatch_envelope` 坏帧在进 handler 前按 schema mismatch 拒绝，合法帧重编码字段不变；`presence_peer_frame` 的 `uid` 不越出 `MAX_UID_BYTES` 且禁尾随字节；`node_stat` 饱和相加零 panic |
| 加密、防重放与验签 | Noise 与 gossip 拒绝任何篡改密文，重放滑动窗口与参照模型一致；`app_signed_token` 与四种 `webhook_signature` 通过验签时必在时间窗内且重签必过 |

### 2. 存储、配置与认证不变式

| 被测对象 | 核心断言不变式 |
| --- | --- |
| 配置与会话记录 | `config_credentials` 仅对合法密文与 TOML 解密成功，重加密可解回原值；`session_record` 损坏或超限时静默清除且重存不延寿；`auth_stored_session` 主体与租户严格匹配行头 |
| JWT、Cron 与搜索响应 | `auth_jwt_claims` 拒绝未签名原始字节，合法签名提取声明严格对齐配置；`task_cron_and_ids` 规范化后下次触发时刻不变且严格递增，ID/游标 `Display`/`FromStr` 往返一致；`search_engine_reply` 不外泄内部错误且条数缺失整批报错 |

### 3. HTTP、路由、分页与对象存储不变式

| 被测对象 | 核心断言不变式 |
| --- | --- |
| 路径、代理链与回跳 | `canonical_path` 消除点段与空段且斜杠数不变；`forwarded_headers` / `forwarded_chain` 超 2048B 回空，严格取右起首个非可信网段 IP；`local_return_path` 与 `fly_return_to` 按 WHATWG URL 解析后恒留本站；`maintenance_bypass` 零 panic |
| 限长、游标与过滤转义 | `grpc_message_limit` 任意分片喂入与整帧模型裁决一致；`seaorm_keyset_cursor`、`sdui_table_cursor`、`fly_table_cursor` 非法回错、合法重签必过；`search_filter_literal` 引号不提前闭合且仅替换注释与字符串外占位符 |
| 对象区间与图片变体 | `object_range_header` 返回 206 时区间非空且在总长内；`object_image_variant`（限缩像素上限防大图 OOM）畸形输入零 panic，产出的 PNG 可二次解码且尺寸合规 |

### 4. Livecell、SDUI 与 Fly 不变式

| 被测对象 | 核心断言不变式 |
| --- | --- |
| 标记安检与富文本清洗 | `livecell_relay_markup` 接受片段无 NUL 且标签完全闭合（末尾拼 `<script>` 或事件属性必拒）；`sdui_markdown` 与 `sdui_rich_text` 仅留白名单标签属性、链接限 `http`/`https`/`mailto` 且富文本二次清洗幂等；`sdui_notification_payload` 仅放行有效封印或合规结构 |
| 表单、主键与 CSV 导入 | `fly_account_form` 拒绝码仅限 413/415/422；`fly_record_key` 解析与显示往返一致；`fly_import_csv` 拦截超 2MiB、超 1000 行、空/重列名与坏引号，成功时列名唯一且行号严格递增 |

## 崩溃处理

1. 取 `artifacts/<target>/` 下的触发样本，在对应业务 crate 内编写常规单元测试复现并修复缺陷。
2. 用 `cargo xtask fuzz cmin` 或手工最小化样本后存入 `regressions/<target>/`，运行 `cargo xtask fuzz replay` 确认回归通过。
