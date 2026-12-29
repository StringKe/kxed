# 验证仓库规则和发布包

改检查逻辑时运行规则测试和受影响的行为用例。改包导出、依赖或宏时，另用消费者工程验证打包后的接口。

[推送钩子](../../tools/xtask/README.md#推送前快检)按[推送规则](../../AGENTS.md)选择检查。纯文档只跑严格文档检查。改动 `xtask` 源码时，钩子检查改动的 Rust 文件格式，并对 `xtask` 运行编译检查。

## 1. 代码形状与零环境进程门禁

```bash
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask manifest-check
cargo xtask docs-check --strict-prose
cargo xtask default-process-smoke
```

| 命令 | 验证对象与通过判据 |
| --- | --- |
| `cargo test --locked -p xtask` | 运行 `xtask` 自身的规则单测与回归用例 |
| `cargo xtask code-shape` | 扫描受跟踪及未忽略的代码与配置文件。检查文件行数、注释、模块布局、测试等待、SQL 隔离、Livecell 样式和 SolidJS 版本 |
| `cargo xtask manifest-check` | 核对工作区依赖、发布版本、依赖方向与 [`procedure-host` 使用范围](../../tools/xtask/src/manifest_check/host_feature.rs) |
| `cargo xtask docs-check --strict-prose` | 核对链接、锚点、配置键、名称和消费者清单，并检查重复内容及段落长度 |
| `cargo xtask default-process-smoke` | 启动零配置真实应用进程，验证默认监听端口、全协议往返与 SIGTERM 优雅退出（见 [runtime 说明](../runtime/README.md)） |

[行数规则](../../tools/xtask/src/code_shape/mod.rs)按物理行计。普通文件上限 350 行，识别为测试的文件上限 500 行，例如 `tests/` 下的文件、`tests.rs`、`*_tests.rs` 和 `*.test.ts`。`Cargo.toml` 和样式文件不受文件行数限制。连续注释通常最多 3 行。触及上限时按职责拆分，文件名使用业务含义。

### 检查不变量模型

在仓库根目录运行 `z3 tests/repo/invariants.smt2`，22 次查询都应返回 `unsat`。每次查询都在寻找违反下表条件的输入。

| 查询 | 条件 | 实现的验证入口 |
| --- | --- | --- |
| 1、2 | 同一字段同一文案的输出数取消息数和规则数的较大值。分别检查初始状态和每一步计数更新 | [错误响应往返](../../crates/core/tests/integration/app_err_response.rs) |
| 3 | UTF-8 前缀字节数等于原长度，当且仅当字符数没有超限 | [截断边界](../../crates/utils/tests/time_and_text.rs) |
| 4 | SSE 中相邻两个换行字节只有 CR 后接 LF 算一次换行。追加字节不改变已扫描位置的判断 | [分块解码](../../crates/runtime/src/procedure/transport/client/http/tests.rs) |
| 5 | 同前缀、同位数的已用工作表后缀不会因游标推进重新可用 | [工作簿读回](../../crates/spreadsheet/src/fly/tests.rs) |
| 6 | 已选过的行不能再次进入同一份选择结果 | [树表选择](../../crates/livecell/src/sdui/table/tests/tree.rs) |
| 7 | 排行榜首写计入榜名和成员，已有成员只改分数 | [容量与排名](../../crates/plugins/src/cache/tests/sorted.rs) |
| 8 | 关系索引起初一致且各操作依序成功时，按子键、父键清理后，三份索引只保留与删除点无关的边 | [关系清理](../../crates/plugins/src/auth/engine/store_contract.rs) |
| 9 | 同一 Hub 按远端版本推进。切换来源时只接受全量快照，重放同一快照不重复应用 | [来源与版本](../../crates/plugins/src/auth/engine/store_authority.rs) |
| 10 | 同一渠道的两个同版本写入由唯一键串行提交，冲突方能读回已提交记录时恰好一个成功 | [并发发布](../../crates/plugins/src/nsh/store/tests.rs) |
| 11 | 一次成功的原子更新发放满足时间基数和严格递增要求的最小令牌。无可表示的后继时拒绝发号 | [发号边界](../../crates/runtime/src/resident/fence_tests.rs) |
| 12 | 本地水位有合法后继、时钟不变且没有其他发号时，吸收前任后首个令牌大于两个水位，领先不超过 24 小时 | [接管握手](../../crates/runtime/src/resident/placement/claim/tests/fencing.rs) |
| 13 | 以 15 秒等间隔复查，迟读后下一次仍落在原相位。已完成的检查结果最多复用 1 秒，且不跨过下次到期点 | [迟读与续订](../../crates/runtime/src/procedure/tests/streams.rs) |
| 14 | 5xx 响应中，已生成的认证 Cookie 只有在记录已保存且标识变更时才随响应返回，最多取一次 | [会话轮换](../../crates/plugins/src/auth/tests/stateful/guards/mod.rs) |
| 15 | `auth_edges` 的复合主键和查询索引声明列最多占 3072 字节。原父索引在每字符 4 字节时占 3080 字节 | [生成的 MySQL DDL](../../crates/plugins/src/auth/engine/store_sql/tests/edge_indexes.rs) |
| 16 | 同一状态的文案和颜色可独立更新，写入不影响其他键 | [状态显示](../../crates/livecell/src/sdui/tests/state_display.rs) |
| 17 | 缺号对象从已有最大整数之后依次补号，达到 `u64::MAX` 后停止分配 | [集合操作](../../crates/livecell/src/store/tests/collection_calls.rs) |
| 18 | 等待根锁期间发生接管、租约到期或封图时，持旧租约的请求不能追加新子任务 | [等锁后再写](../../crates/runtime/tests/task/storage_sql/graph_store/root_writes.rs) |
| 19 | SSE 跨块的 CRLF 只计一次换行，空块保留前一块末尾的 CR 状态 | [逐字节切分](../../crates/plugins/assets/rpc-ts/client/tests/cursor.test.ts) |
| 20 | WebSocket 帧有序号时连同代际一起更新，缺序号时两者都保留 | [续订游标](../../crates/plugins/assets/rpc-ts/client/tests/ws_cursor.test.ts) |
| 21 | Webhook 领取令牌逐轮不同时，旧响应在接管后无法覆盖新租约或结算历史 | [延迟响应](../../crates/plugins/src/webhook/tests_sql/ownership.rs) |
| 22 | 延后同组后续投递时，仅归还本批仍持有的待发记录。重复归还不改变结果 | [分组投递](../../crates/plugins/src/webhook/tests_sql/ownership.rs) |

模型假定输入是合法的 UTF-8、已分配的工作表名不会被删除。时间与计数使用数学整数，令牌发放和接收显式限制了取值范围。查询只证明表中假设下的模型性质。Rust 的实际行为由表中的用例另验。

运行 `z3 tests/repo/xlsx-integers.smt2` 检查 [XLSX 整数读写](../../crates/spreadsheet/tests/xlsx/integers.rs)和[回执行号](../../crates/spreadsheet/src/fly/tests.rs)。三次查询都应返回 `unsat`。模型使用 IEEE 754 binary64 和二进制补码，分别检查下列性质。

- 把 `i64` 转为 binary64 再用 `i128` 比对，仅当原数可精确表示时才写入数字单元格。
- 无符号行号的最高位为 1 时，直接转为有符号整数会改变数值。
- 将有限且没有小数部分的浮点数经 `i128` 转为 `i64`，成功的范围恰为 `[-2^63, 2^63)`，不会把上界读成最大整数。

运行 `z3 tests/repo/task-ownership.smt2` 检查任务租约、提交批次与幂等键，十一次查询都应返回 `unsat`。

- [交还租约](../../crates/runtime/tests/task/storage_sql/group_commit/mod.rs)的模型假定同一命名空间内每个任务 ID 对应唯一记录。中途没有重领时，连续两次交还至多成功一次。过期、终态、未知格式或令牌不匹配都不能改变记录。同一进程重领时递增代次，删除后复用 ID 时更换实例号。不同任务的检查时刻各自固定，交换更新次序不改变结果。
- [批量交还](../../crates/runtime/tests/task/storage_sql/group_commit/releases.rs)按任务 ID 与租约的完整组合匹配。假定一批里的任务 ID 不重复，每条请求至多更新一行。任取一条未命中的请求，其余请求合计更新的行数必然小于整批请求数。因此，只有更新数与请求数相等时才能全部确认。部分命中须回滚，再按每条请求重试时的状态判定。
- [幂等提交](../../crates/runtime/tests/task/storage_sql/idempotent_retry.rs)的模型允许事务快照过时。假定候选 ID 唯一、过期残留已清理、锁定的有效记录在决策结束前不变。即使幂等键已被接管，或竞争者在预读后才提交，相同内容也应取得当前任务 ID，不同内容返回冲突。
- [表与占用归属](../../crates/runtime/tests/task/storage_sql/ownership.rs)按优先级排序后的队列做归纳。空批次没有异表请求，每次只加入与首项使用相同表配置的请求，批内的表配置保持一致。对同一任务 ID，只有完整令牌相同才能取走本地占用。即使两个实例的领取序号相同，数据库中的新实例也能阻止旧实例修改占用。

模型不推断数据库隔离级别、锁等待时间或提交是否成功。SQLite、PostgreSQL、MySQL 和 TiDB 上的任务存储测试验证实际事务行为。

## 2. 发布包外部消费者门禁（`package`）

```bash
cargo xtask package
```

`cargo xtask package` 按以下三步验证发布包脱离工作区后的独立可用性：

1. 核对工作区发布包的 `documentation` 和 `readme`，将可发布包和第 0 层依赖打包为 `.crate` 归档。
2. 增量解包至 `target/package-consumers/crates`（保留未变文件 mtime 并共享 `target` 目录避免重复编译）。
3. 为 `tests/repo/fixtures/` 下的每个消费者工程独立生成锁文件并运行 `cargo run --locked --quiet`。本地依赖映射指向解包目录，消费者不会继承仓库的第三方源码补丁。

排查时按[消费者构建流程](../../tools/xtask/src/package/consumers.rs)区分归档缺文件、外部依赖解析失败和运行断言失败。修改 `fixtures/` 中的源工程后重跑，避免直接改生成的副本。通过该检查可以证明本地归档供外部工程使用，不代表版本已经发布到 crates.io。

`cargo xtask docs-check` 核对下表与消费者工程目录是否一致。

| 消费者工程 | 依赖组合方式 | 验证的核心契约 |
| --- | --- | --- |
| [`package-consumer`](fixtures/package-consumer) | 仅依赖 `kxed`（开启安全、授权、缓存、Redis、SeaORM、检索与 Fly 等特性） | 默认装配 `TestApp` 生命周期、HTTP 路由、`#[event]`、`#[task]`、`#[kxed::main]` 与 Fly 类型导出 |
| [`official-plugin-consumer`](fixtures/official-plugin-consumer) | 直接依赖官方插件包（认证、缓存、数据库、安全和会话） | `PluginHarness` 下多插件协作，以及缺失 `redis`/`database` 配置段时的启动期 fail-closed |
| [`direct-plugin-consumer`](fixtures/direct-plugin-consumer) | 直接依赖 `kxed-core`、`kxed-livecell` 与 `kxed-plugins`（不经 facade） | 自建 `PluginManager` 注入 `ProcessTopology`、组合第三方插件，并驱动 Livecell 挂载与 morph |
| [`renamed-facade-consumer`](fixtures/renamed-facade-consumer) | 将 `kxed` 依赖重命名为 `backend` | 验证 `#[event]`、`#[on]`、`#[task]`、`#[dispatch]` 与 `#[backend::main]` 在包重命名后宏展开与运行正常 |
| [`ws-plugin-consumer`](fixtures/ws-plugin-consumer) | 仅依赖最小契约内核 `kxed-core` | 第三方插件同时挂载 HTTP 路由与 `WsRoutes`、拦截保留探针路径，并接入原生 axum 服务完成 WS 往返 |
| [`fly-consumer`](fixtures/fly-consumer) | 直接依赖 `kxed-livecell` | 基于自定义只读服务挂载 Fly 列表与详情页，证明应用层包可脱离宿主独立渲染 |
| [`fly-seaorm-consumer`](fixtures/fly-seaorm-consumer) | 直接依赖 `kxed-livecell`（`storage-sqlite`） | 验证标准 CRUD、跨租户与外键篡改拦截、记录动作调用 `ProcedureRunner` 及一对多/多对多关联操作 |
| [`task-redis-consumer`](fixtures/task-redis-consumer) | 组合 `kxed` 与 `kxed-runtime` 的 Redis 存储导出 | 验证 `RedisTaskStore` 契约、Valkey URL 校验及 `App::check_config()` 离线预检不发起真实网络连接 |
| [`redis-tls-consumer`](fixtures/redis-tls-consumer) | 仅依赖 `kxed`（开启 `redis-tls` 混编 `ring` 与 `aws-lc-rs`） | 验证双密码学后端共存且未设全局默认 `CryptoProvider` 时，`rediss://` 连接失败正常报错而不触发 rustls panic |

## 3. 功能开关的浏览器布局

按[贡献指南](../../CONTRIBUTING.md)在 `crates/livecell/web` 运行 `npm ci` 并准备好 Chrome，再从仓库根目录运行以下命令。

```shell
cargo test --locked -p kxed-plugins --features settings-fly,seaorm-sqlite,testing --lib settings::fly::flags::tests::integration::layout:: -- --include-ignored --test-threads=1
```

Rust 测试用内存 SQLite 启动插件，设置全局开关后挂载实际页面。[浏览器脚本](flags-layout.mjs)读取挂载结果，在五档字号下检查开关默认、悬停、按下三种状态，并核对 320 至 640 像素宽的页面能否完整显示长标识与操作按钮。
