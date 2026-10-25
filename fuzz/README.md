# kxed-fuzz

对 kxed 接收不可信字节的解码入口做覆盖引导的 fuzz，入口按字节的来源分四组：

- 节点之间：Fabric 帧与握手、gossip 报文、Task 与 Resident 的跨节点 wire、跨进程 dispatch 的帧头键与信封（`dispatch_envelope`）、业务载荷的 CBOR 解码（Task 的 `task_payload`、Resident 的 `resident_payload`，Event payload 与 `#[dispatch]` 参数、应答的 `event_payload`）、随 reply 回传的业务错误（`app_err_wire`）、`stat` 命令读回的远端节点快照（`node_stat`）。
- 存储读回：存储记录、session backend 读回的记录字节（`session_record`）、认证 SQL 存储读回的认证记录 body（`auth_stored_session`）、加密配置文件 `<config-dir>/credentials/<environment>.toml.enc` 的内容（`config_credentials`）、外部检索引擎写入后的回包（`search_engine_reply`）。
- 客户端连接：SeaORM keyset 分页回传的 `after` 游标（`seaorm_keyset_cursor`）、业务 TCP 切帧、流式 gRPC 请求的单条消息上限（`grpc_message_limit`）、HTTP 请求头、`Host` 与 URI authority 的主机名解析（`http_host`）、请求路径规范化（`canonical_path`）、可信代理来源头（`forwarded_headers`）与多层可信代理链（`forwarded_chain`）、维护放行 cookie 与放行路径（`maintenance_bypass`）、登录后回跳的 `return_to`（`local_return_path`）、对象下载的 `Range` 请求头（`object_range_header`）、生成图片变体时读到的上传图片（`object_image_variant`）、bearer JWT 的校验与 claims 解析（`auth_jwt_claims`）、URL 文本、客户端带回的签名 token、签名 URL、带用途的 `decrypt` 密文与 signed、private cookie（`app_signed_token`）、入站 webhook 四种签名格式的签名头、时间戳头、消息 id 与原始 body（`webhook_signature`）、浏览器 channels 订阅的控制帧（`channel_request`）、客户端提交的 Cron 表达式、Task 与 Cron id 文本和死信翻页游标（`task_cron_and_ids`）、检索过滤值写进 Meilisearch、Typesense 与 Lake 查询时的转义（`search_filter_literal`）。
- Livecell 与 Fly：Livecell 浏览器消息与跨节点转发、组成员送来的 morph 标记检查（`livecell_relay_markup`）、Fly 账户表单的 POST 体（`fly_account_form`）、Fly 记录路由的主键段（`fly_record_key`）、Fly 详情、编辑与新建页带回列表的 `return_to`（`fly_return_to`）、Fly 列表导入的 CSV 文件（`fly_import_csv`）、用户写的 Markdown（`sdui_markdown`）、浏览器提交的富文本 HTML（`sdui_rich_text`）、通知通道里的富通知载荷（`sdui_notification_payload`）、浏览器回传的表格游标（`sdui_table_cursor`、`fly_table_cursor`）。

本目录是独立的 nightly workspace，工具链日期写在 `rust-toolchain.toml`，`Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生，不单独升级。

## 命令

| 命令 | 作用 |
| --- | --- |
| `cargo xtask fuzz list` | 列出 target |
| `cargo xtask fuzz run --seconds 60` | 写入种子后并发运行全部 target，`--target <name>` 只跑指定 target |
| `cargo xtask fuzz replay` | 逐个回放 `regressions/<target>/` 下的输入 |
| `cargo xtask fuzz cmin --target <name>` | 最小化语料 |
| `cargo xtask fuzz lock` | 改动 `Cargo.toml` 或根锁后重新派生 `Cargo.lock` |

运行需要 `cargo install cargo-fuzz --version 0.13.2 --locked`。语料、崩溃样本与日志分别在 `corpus/`、`artifacts/`、`logs/`，不入库。

## 结构

- `src/lib.rs` 的 `TARGETS` 登记全部 target，`fuzz_targets/<name>.rs` 是对应的 libFuzzer 入口。
- 只经 crate 私有路径可达的解码入口放在各 crate 的 `fuzz` feature 下（`kxed_fabric::fuzz_entry`、`kxed_task::fuzz_entry`、`kxed_presence::fuzz_entry`、`kxed::fuzz_entry`、`kxed_plugin_auth::fuzz_entry`、`kxed_plugin_security::fuzz_entry`、`kxed_plugin_livecell::fuzz_entry`、`kxed_livecell_sdui::fuzz_entry`、`kxed_livecell_fly::seaorm::fuzz_entry`、`kxed_plugin_seaorm::fuzz_entry`、`kxed_plugin_object_store::fuzz_entry`、`kxed_core::credentials_fuzz_entry`）；其余 target 在 `src/` 下直接调用公开 API。
- 每个入口返回输入是否解码成功。`tests/seeds.rs` 确认每个 target 至少有一个被接受的种子，并在设置 `KXED_FUZZ_SEED_DIR` 时把种子写成初始语料。
- `dict/<target>.dict` 是 libFuzzer 字典，存在时自动传入。
- 新 target 的 `-max_len` 写在 `Cargo.toml` 的 `[package.metadata.kxed-fuzz.max-len]`，默认 4096。

## 不变式

- postcard 接受冗长 varint，CBOR 接受不定长与非最短整数，同一个值有多种字节形式，所以 postcard 与 CBOR 类 target 断言「重编码后能解开且编码幂等」，不断言重编码与原输入逐字节相等；CBOR 解码后有尾随字节按解码失败处理，内容不定长的 bignum 在解码时拒绝，所以业务载荷第一次重编码即幂等。
- 每字段都按位校验的格式（Fabric Hello、gossip kv 值）断言逐字节相等。
- `dispatch_envelope` 走执行侧同一条拆键与解码路径，解不开的帧在 handler 之前按 schema mismatch 拒绝；解出的信封重编码后帧头键、名字、版本、参数与操作者都不变。
- 加密层断言伪造或篡改的密文一律被拒绝，重放窗口与参照模型逐条一致。
- `config_credentials` 把字节当作加密配置文件的内容，用固定密钥按 `production` 环境解密并解析成配置层：解不开或不是 TOML 只能得到错误；解开的明文用同一把密钥再加密后解回同一内容。
- `presence_peer_frame` 首字节选 put、evict 或 sync 帧，解出的 uid 必须是原 payload 内的切片且不超过 `MAX_UID_BYTES`，重编码后解回同一个值；带尾随字节的帧按解码失败处理。
- `canonical_path` 断言接受的路径斜杠数不变、没有点段与中间空段，不含 `%` 的结果再规范化不变。
- `forwarded_headers` 断言三个来源头合计超过 2048 bytes 时取不到来源，有 `X-Forwarded-For` 时结果只由最后一个值的最右一项决定。
- `forwarded_chain` 首字节选出可信代理网段，其余字节同 `forwarded_headers`：没有可信网段时结果与单层解析相同；从 `X-Forwarded-For` 取到可信地址时，链上每一项都必须可解析且可信。
- `local_return_path` 断言被 `kxed_core::local_return_path` 接受的值原样返回，按 WHATWG URL 规则相对 `https://app.test/` 解析后 origin 仍是本站。
- `maintenance_bypass` 把字节当作 Cookie 头与请求路径，校验维护放行 cookie 与 `/_kxed/maintenance/<secret>` 路径，不得 panic。
- `webhook_signature` 用首字节选 kxed、Stripe、GitHub 或 Standard Webhooks 格式，其余字节拆成该格式的各个头值与原始 body，按固定时刻验签；验过的签发时刻必须在容差窗口内，用同一时刻与 id 重签的头必须再验过。
- `node_stat` 把字节按 management `/stat` 的单节点快照与 `?cluster=1` 的收集结果解码，解出的快照走文本与 JSON 两条汇总路径，汇总不得报错或 panic，求和按饱和加法。
- `grpc_message_limit` 按任意分段把请求体喂给生产的帧头状态机，放行与否必须与逐条读帧头的参照模型一致，放行的流里每条声明长度都不超过上限。
- `fly_record_key` 按整数、文本与复合主键解析路径段，接受的段显示后与原文相同，再解析得到同一个键。
- `fly_return_to` 把字节当作 `/t/acme/orders` 子页的查询串交给 `ResourceRoutes::return_to`：取回的地址要么是列表本身，要么是列表加 `?` 开头的查询串，不含 `#`、空格与控制字符，不超过 2048 字节，相对 `https://app.test/` 解析后 origin 是本站、路径仍是列表；它经 `append_return_to` 记进编辑页地址后再读一遍，得到同一个地址。
- `session_record` 断言解不开或超限的记录按不存在处理并从 backend 删除、load 不报错，解开的记录 id 取 cookie 的 id，重新保存不延长到期时间、data 不变，再保存一次读回的记录不变（data 是 HashMap，不比较字节）；该断言依赖 `serde_json` 的 `float_roundtrip`。
- `auth_jwt_claims` 用固定 HS256 密钥、issuer、audience 与 `tenant` claim 编译生产的 JWT 校验器：字节原样当 bearer token 时不知道密钥，必须被拒；同样的字节当 claims 段用这把密钥签名后校验，接受时身份的 subject 与 tenant 取自 `sub` 与 `tenant`，`iss`、`aud` 是配置值，`exp` 在宽限内未过期，`nbf` 已到。
- `auth_stored_session` 按第一个 `0` 字节分成行 id 与 `body` 列，走 SQL 认证存储读回同一个解码：解开的记录 id、subject 与 tenant 与行一致，组身份与判活不 panic，重新编码不超过 32768 字节时解回同一份记录。
- `fly_account_form` 走生产 `Form` 提取器：拒绝时提取器状态只能是 413、415 或 422，接受时每个字段的必填与长度校验结果与按上限直接判定一致。
- `livecell_relay_markup` 断言被接受的 HTML 不含 NUL，且所有结构已在输入内闭合：末尾追加 `<script>`、内联事件属性或注释后必然被拒绝。
- `sdui_markdown` 断言渲染结果只含 pulldown-cmark writer 自己的标签与属性，`href` 与 `src` 按浏览器的解析方式（先解实体，去掉首尾空白与其中的 tab、换行）不落到 http、https、mailto 以外的 scheme，每个 `id` 都是 `kxed-fn-` 加小写十六进制（只有脚注写 id，用户标签不原样进 id）。
- `sdui_rich_text` 断言 `sanitize_html` 的结果只含 `RichText` 白名单的 12 个标签，属性只有 `a` 的 `href` 与固定取值的 `rel`，`href` 按同样的浏览器解析方式必须是 http、https 或 mailto 的绝对地址；浏览器重新解析可能改变树形，所以再清洗一次的结果同样要满足这些条件。
- `sdui_notification_payload` 断言没有标记键的 message 整串当标题，结构化载荷的 color 与 class 只剩合法 token，重编码与 `strip_unsealed_html` 都不改变解码结果；`reseal_peer_html` 全部放行时拒绝数为 0，按谓词过滤时结果里的图标与动作都满足谓词，标题、正文、时长与 class 不变。
- `task_cron_and_ids` 断言接受的 Cron 表达式的规范化形式与持久形式再解析后触发时刻不变，取下一次 occurrence 不 panic 且严格晚于起点；接受的 `TaskId`、`CronScheduleId`、`CronOccurrenceId` 与 `DeadLetterCursor` 文本按 Display 写回再解析得到同值，`DeadLetterCursor` 经 serde 字符串解码的结论与 `FromStr` 相同。
- `sdui_table_cursor` 用 `MemoryRecords` 解码任意 token，只能得到一页或错误，得到的一页给出的上一页与下一页游标必须被接受。
- `fly_import_csv` 走 `ImportAction` 导入路由同一个解析器：去掉 BOM 后按 `csv` crate 读出列名行与数据行，超过 2 MiB、超过 1000 行、列名为空或重复、非 UTF-8 与引号不配对都是文件级错误；解析成功时列名去掉首尾空白后唯一，数据行行号严格递增、大于列名行的行号且不超过文件的行数（`\r\n`、`\n` 与单独的 `\r` 各算一次换行）。
- `fly_table_cursor` 走 Fly SeaORM 数据源与 `cursor_rows` 相同的组装：`CursorPlan::new` 解码 token，边界值按整数、可空文本、时间与主键列转换类型后写进 SQL 条件，并按 PostgreSQL、MySQL、SQLite 生成语句，不连接数据库；任意 token 只能得到计划或错误，计划按原边界签发的游标必须再被接受。
- `object_range_header` 的前 8 字节是对象大小，其余字节是 `Range` 请求头，走 `download` 与 `inline` 判定区间的同一条路径：得到 206 时区间非空且落在对象之内。
- `object_image_variant` 走 `ObjectStoreClient::variant` 的同一组头部探测、解码与编码，像素上限降到 65536 以免一轮 fuzz 因合法大图耗尽内存：任意字节都不 panic，探测通过且解码成功时产出的 PNG 能再次解码，宽高不超过 16x16。
- `search_filter_literal` 按第一个 `0` 字节分成过滤值与一段原始 SQL：过滤值经 Meilisearch 的双引号转义、Lake 的单引号字面量反转义后得回原值，引号不提前闭合；Typesense 一律包进反引号，含反引号时拒绝；Lake 的 `?` 绑定只替换引号与注释之外的占位符，绑定结果后接一个 `?` 仍能再绑定，原始 SQL 能否绑定与参数值无关。
- `search_engine_reply` 的首字节选回包：偶数时其余字节是 Typesense 导入端点的逐行结果，为奇数时是 Meilisearch 的 task 状态。导入结果解码失败只能得到固定的错误文本，逐条失败只有固定原因，结果行与提交的文档逐一对应、少一行时整批报错；task 的失败原因只带合法错误码，回包里的 `message` 不外泄，`internal` 与 `system` 类失败归为 `Unavailable`。
- `seaorm_keyset_cursor` 走 `PaginateJson::cursor_json` 解 `after` 的同一条路径：首字节选排序列组合（整数、文本、uuid、时间与四列组合），其余字节当作游标文本，列数或列值类型不符只能得到 400，被接受的边界值重新签发后能解开的都解回同一组值，不连接数据库。

## 崩溃处理

1. 用 `artifacts/<target>/` 下的输入在所属 crate 写一条普通单测，修复产品代码。
2. 把最小化后的输入复制到 `regressions/<target>/`，运行 `cargo xtask fuzz replay`。
