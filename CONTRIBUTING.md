# Contributing

产品与技术文档按 [文档索引](docs/README.md) 分工。行为改动同步对应合同、指南、示例和部署资产。Plugin SPI 与 SDUI 扩展点分别由 [Plugin 指南](docs/PLUGIN.md) 和 [组件扩展指南](docs/LIVECELL-COMPONENT.md) 定义。

已进入契约的 API、Plugin lifecycle、协议、配置、指标、部署矩阵和退出路径都是当前完成面。确实缺少当前运行证据时使用 `UNKNOWN`，并写清影响与解除条件，不能把功能改写成延后交付。

## 产品边界

- kxed 是普通 Rust backend framework，不是 CLI、生成器或独立分布式产品。
- `kxed` 是官方便利组装，不是强制依赖边界；应用可以直接组合 capability crate、官方 Plugin package 和第三方 Plugin。
- N=1 与 N>1 使用同一源码、binary、facade 和 handler，应用不选择 node identity、工作迁移或选主。
- Fabric 是 Plugin 下方的 runtime substrate，不是 Plugin。启动和退出顺序始终是 `Fabric boot -> Plugin lifecycle -> Plugin shutdown -> Fabric shutdown`。
- Plugin lifecycle 是六阶段 `build -> start -> ready -> begin_drain -> drain -> shutdown`。`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历，整轮 `begin_drain` 返回之后才执行第一个 `drain`；`begin_drain` 只停止接纳，收尾留给 `drain`。cleanup 的子预算从 `PluginDrain::total_budget()` 与 `slice(fraction, floor)` 派生，不写死常量。
- `App::new()` 绑定 facade 私有默认 assembly；Presence、Event、Task、Resident、Mailbox 和 Transport 与 custom Plugin 共用 lifecycle。
- 进程能力只从 `server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 派生；部署 preset 不是 Rust API。
- Config Repository 是框架、官方 Plugin 和业务 Plugin 的唯一配置入口，不增加平行的扁平环境变量解析。

## 仓库规则

- `crates/` 是契约内核与 facade，都不实现 Plugin；`capabilities/` 是默认 assembly 无条件注册的 Plugin；`plugins/` 是 optional facade feature 选入的官方集成；`examples/` 同时证明便利组装和 direct package 组合。
- `benchmark/` 直接链接当前产品代码，不保存替代 runtime、传输原型或第二份 lockfile。
- `deploy/compose`、`deploy/ec2`、`deploy/k8s` 和 `deploy/observability` 运行相同 full-backend image。
- 每个代码文件最多 350 个物理行，每个连续注释块最多 3 行；按职责拆成有语义的 module，不使用数字分片绕过门禁。
- 代码注释和 rustdoc 使用简体中文，只解释 WHY；技术术语、命令和 API 名称保持 English。
- 保护 unrelated work，不重写他人变更。提交使用 Conventional Commits 中文变体 `type(scope): 简体中文 subject`：`type` 取 feat/fix/docs/style/refactor/perf/test/build/ci/chore，`scope` 为模块或域的英文短名且必填，均小写；subject 与 body 用简体中文，术语、命令、路径和 API 名保持 English。按可独立验证的逻辑部分增量提交。

## 文档维护

文档职责见 [文档索引](docs/README.md#文档职责)。README 保留用途、最短接入和导航；设计解释机制与选择理由；配置和 API 细节只在主参考文档维护。教程写操作与预期结果，某次测试结果单独存入 `docs/verification/`。不得把工作日志、修订过程或未采用方案追加进产品文档。

移动或拆分文档时同步目录入口、相对链接、标题锚点、PR 模板和 `.stdai/standards/` reference。带 stdagent marker 的文件只通过源生成。仓库只启用 `claude-code` 与 `codex`；改源后执行 `stdagent sync --strict`、`stdagent status` 和 `stdagent budget --rendered`。

## 测试原则

测试必须通过 API、编译结果、进程行为、协议 round-trip、状态、错误、指标或退出结果证明合同。不得读取产品源码文本、注释或函数拼写来断言实现存在，也不得用生成一段 consumer source string 代替真实 facade package 和行为验证。

Plugin 测试可以通过 facade `testing` feature 使用 `kxed::testing::PluginHarness`，也可以直接通过 `kxed-core` testing feature 使用同一 harness。跨 crate consumer 使用 `cargo xtask package` 从真实 crate tarball 编译默认 `kxed` 组装和 direct `kxed-core`/官方 Plugin 组合：每个 consumer 是 target 目录下的独立工程，只用自己声明的 feature 解析，共用持久的 `package-consumers/target`。

宏的依赖改名 consumer 位于 `crates/macros/tests/fixtures/`，作为 workspace member 共享根 `Cargo.lock`，不维护独立锁文件。每个 consumer 的 `main` 断言由同名 bin 的测试运行，随 gate 的 nextest 执行；gate 的 examples 步另以 default features 检查它们能编译。

修复一类错误时搜索全部同模式位置。新增配置必须进入 typed `ConfigSection` 并覆盖 source precedence、错误脱敏和 fail-closed 测试；新增 Plugin 必须覆盖 dependency、readiness、task ownership、rollback、`begin_drain` 与 `drain` 的两轮顺序和 shutdown。

## 本地门禁

仓库固定使用 Rust `1.98.0`。提交前从仓库根目录运行：

```bash
cargo xtask gate
```

它按下面的顺序执行全部步骤，在首个失败处停止，逐步打印 `PASS`/`FAIL` 与耗时，并给出恢复命令。修好之后用 `cargo xtask gate --from <step>` 从失败那一步继续，不必从头重跑；`--only <step>` 只跑一步，`--list` 打印全部步骤名。

`cargo xtask gate` 等价于依次执行：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
tree="$(cargo tree --locked --workspace --all-features --target all -i rkyv@0.7.46)" && test -z "$tree" && cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
CARGO_TARGET_DIR=target/all-features cargo nextest run --no-run --locked --workspace --exclude xtask --all-targets --all-features
CARGO_TARGET_DIR=target/all-features cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features
CARGO_TARGET_DIR=target/all-features cargo test --locked --all-features --doc -p <rustdoc 含代码块的 package>...
cargo check --locked -p 'kxed-example-*'
cargo xtask guide-check
cd plugins/livecell/engine && vp check && vp test && vp run bundle && test -z "$(git status --porcelain --untracked-files=all -- assets/)"
cargo build --locked -p kxed-example-full-backend -p kxed-example-hello && cargo build --locked -p kxed-example-livecell-cluster && cargo build --locked -p kxed-example-livecell-foundation
cargo xtask default-process-smoke & cargo xtask livecell-cluster-smoke & cargo xtask task-cluster-smoke & wait
cargo build --locked -p kxed-example-livecell-foundation && KXED_EXAMPLE_HTTP_BIND=127.0.0.1:<空闲端口> target/debug/kxed-example-livecell-foundation & cd plugins/livecell/engine && KXED_BROWSER_BASE_URL=http://127.0.0.1:<空闲端口> vp test run --config e2e/vite.config.ts
```

发布 crate 或改动部署配置前另外运行 `cargo xtask release`，选项与 gate 相同。它只保护发布产物与部署配置，不进入日常 gate：

```bash
cargo xtask package
deploy/compose/validate.sh
tests/deploy/static.sh
```

`package` 从 `cargo metadata` 取出 workspace 里没有 `publish = false` 的包，一次 `cargo package` 打包，再把 `tests/repo/fixtures/` 下每个 consumer 工程对解包后的 tarball 编译运行。gate 不生成 rustdoc HTML：文档示例由 `doctest` 步编译运行，HTML 由 docs.rs 在发布时构建。

`--all-features` 三条用独立的 `CARGO_TARGET_DIR`。`--all-targets` 不编译 doctest，所以 rustdoc 示例（包括用 `include_str!` 引入 README 的 crate 文档）由单独的 `--doc` 步骤验证。`cargo test --doc` 对每个 library 串行跑一次 `rustdoc --test`，没有代码块的 crate 也要完整展开一遍，因此 doctest 步骤先扫描 library 源码：doc 注释含代码块，或 `include_str!` 引入的文件含代码块（路径不是字面量时按含有处理）的 package 才进入 `-p` 列表。没有代码块的 crate 产生不了 doctest，覆盖不变。workspace 的 all-features 组合与 example、smoke 用的 default features 组合 fingerprint 不同，共用一个 target 目录会让两组互相失效缓存，每次切换都全量重编整条依赖链。分开之后两套缓存并存。

测试分两步：`test-build` 用 `--no-run` 只构建全部测试 binary，`test` 用同一组参数运行，cargo 判定产物已是最新后直接进入执行，两段分别计时。

example check、`guide-check`、`smoke-build` 与三个 smoke 都用 default features，中间不插入 all-features 命令。`smoke-build` 在 `browser-assets-clean` 之后一次构建三个 smoke 用的 example（livecell 引擎经 `include_str!` 内嵌 `assets/`，所以排在 bundle 之后）；`cluster-smokes` 步随后并发运行 `default-process-smoke`、`livecell-cluster-smoke` 与 `task-cluster-smoke`，三者端口、进程与临时目录互不重叠，全部结束后汇总失败。三个原步名仍可用 `--only` 单独运行。

教程代码由 `guide-check` 步编译验证：它按固定句式从 [`docs/GUIDE.md`](docs/GUIDE.md) 与 [`docs/FLY-GUIDE.md`](docs/FLY-GUIDE.md) 重建两个独立工程，写到 `target/guide-check/<guide>`（每次先清空），把 `kxed` 依赖改成指向 `crates/kxed` 的 path 依赖并带上根 manifest 的 `[patch]` 与 `[profile]`，复制根 `Cargo.lock` 后执行 `cargo check --offline`，构建目录是共用的 `target/guide-check/cargo-target`。复制来的 lock 必然要增删条目，`--locked` 会拒绝，`--offline` 保证只用 lock 里已有的版本。识别的句式是：「新建 `P`：」新建文件；「在 `P` 末尾追加……：」追加到已新建的文件；「……`P` 的完整内容是：」「`P`：」「写 `P`：」与标题 `## N. P` 给出整份文件；「`P` 加……：」是示意片段，之后必须出现同一文件的完整内容；不含文件路径的标记行之后的片段跳过。标记行提到文件路径却不属于以上句式、追加到未新建的文件、片段没有被完整内容覆盖、`src/*.rs` 没有在最终 `src/main.rs` 里 `mod` 声明，都直接报错并给出行号。改教程时沿用这些句式，`cargo test --locked -p xtask` 会先在解析层验证两份教程。

首个失败处停止并报告，不跳过后续门禁再汇总。`vp` 是 `plugins/livecell/engine` 的 browser toolchain 入口，只在该目录下运行；`vp check` 执行 Oxfmt 与 Oxlint，`vp test` 执行 Vitest，`vp run bundle` 从唯一入口 `browser/index.ts` 产出 `assets/runtime.js` 与 source map。bundle 必须与仓库内 `assets/` 逐字节一致；`git status --porcelain --untracked-files=all -- assets/` 非空表示提交里少了 bundle 产物，改动的已跟踪文件与新产出的未跟踪文件都算。`browser-regression` 步由 xtask 在空闲端口启动 `examples/livecell-foundation`，用 playwright-core 驱动本机 Chrome（`KXED_BROWSER_CHROME` 可指定可执行文件）跑 `e2e/`：每个页面在亮色、暗色与 375px 移动视口下不得有脚本错误、失败请求、横向溢出和 axe-core WCAG 2.1 AA 违规，另外覆盖 morph、导航、表格搜索、Resource 保存、主题切换与 runtime 体积和 morph 耗时预算。`cargo xtask livecell-cluster-smoke` 是唯一启动两个真实 OS 进程的 Livecell 门禁，覆盖 Pinned 归址转发、共享存储上传与 owner SIGKILL 后的重挂，workspace test 里的同进程 scripted peer 不能替代它。`cargo xtask task-cluster-smoke` 用两个 `examples/full-backend` 进程和共享数据库验证 lookup/status/result/cancel、执行者 SIGKILL 后同一任务接管完成、Cron 取消不复活，以及原调度进程退出后计划继续触发。

`test` 步用 nextest（`cargo install cargo-nextest --locked`）：`cargo test` 逐个串行运行约一百个测试 binary，nextest 跨 binary 并行，并在 `--no-fail-fast` 下一次给出全部失败清单。nextest 不执行 doctest，rustdoc 示例由紧随其后的 `doctest` 步验证，单独诊断时用 `cargo xtask gate --only doctest`。比较覆盖时按测试清单计数，不累加测试子进程重复输出的结果。命令语义见 [Cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html) 和 [Nextest](https://nexte.st/)。

根 `Cargo.toml` 的 `[profile.dev]` 使用 `line-tables-only`，依赖包关闭 debug info；`[profile.test]` 完全关闭 debug info，省掉每个测试二进制的 dsymutil，代价是 backtrace 帧没有行号，断言与 panic 的 file:line 不受影响。调整这两项会触发重新构建，不作为临时加速手段。

门禁里最贵的是 `--all-features` 的 clippy、test-build 与 test，以及 default features 的 example check 与 `guide-check`。同一轮工作里它们只跑一次：接线阶段只跑 `cargo check`，完整门禁放在最后一次性执行，中间不要提前跑一遍再被后续改动作废。失败后用 `cargo xtask gate --from <step>` 续跑，不要重新执行整条。

不要为了加速删 `target/`。`cargo clean` 换来的是几十分钟全量重编，不是加速。

依赖门禁是 gate 的 `advisory` 步骤，可用 `cargo xtask gate --only advisory` 单独运行。它需要 `cargo install cargo-audit --locked`，工具缺失时该步骤为 `FAIL`。步骤固定为：

```bash
tree="$(cargo tree --locked --workspace --all-features --target all -i rkyv@0.7.46)" && test -z "$tree"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

这个 ignore 只覆盖 lockfile 中没有 active dependency path 的 `rkyv 0.7.46`。出现 active path 时必须立即删除 ignore 并修复，不能继续发布；package 从 lockfile 消失时也必须删除 ignore。`cargo tree` 只有退出 0 且 stdout 为空才算不可达：spec 不再匹配任何 package 时步骤 `FAIL` 并要求删除 ignore，其他 `cargo tree` 错误同样 `FAIL`。原因、现状和解除条件见 [`SECURITY.md`](SECURITY.md)。

除上述 ignore 外，任何 vulnerability 都是 `FAIL`。

## 本地测试服务

ignored 测试与本机诊断用的数据库、KV 和检索引擎由仓库根 `compose.yaml`（project `kxed-test`）统一提供，端口只绑 `127.0.0.1:25xxx`。部署用的 Compose 拓扑在 `deploy/compose/`，与它无关。

先准备口令：把 `.env.example` 复制为 `.env`，每个口令用 `openssl rand -hex 24` 生成；口令只允许 `[A-Za-z0-9._~-]`，这样放进 URL 和 shell 都不需要转义。走镜像源时把 `KXED_SERVICES_REGISTRY` 改成镜像前缀。`.env` 不进版本库，只由 Compose 读取，不要让 shell、direnv 或 mise 自动加载它。

| 命令 | 启动的服务（端口） | 用途 |
|---|---|---|
| `docker compose up -d --wait` | `pg`（25432）、`mysql`（25306）、`redis`（25379） | Task SQL、SeaORM、auth、Fly、Search 同步、plugin-stack 与 session 轮次 |
| `docker compose --profile task up -d --force-recreate -V task-redis task-valkey` | `task-redis`（25380）、`task-valkey`（25381） | Task 的 Redis/Valkey 轮次。套件会 SIGKILL、pause 和重启容器，每轮都用这条命令重建，拿到本轮专用的干净实例 |
| `docker compose --profile tidb up -d` | `tidb`（25400）、一次性的 `tidb-init` | TiDB 轮次，`tidb-init` 建好测试库后退出 |
| `docker compose --profile search up -d` | `meili`（25700）、`typesense`（25108）、`clickhouse`（25123）、`elasticsearch`（25920）、`opensearch`（25921） | 外部检索引擎，占内存较多，按需启动 |
| `docker compose --profile tools build netfilter` | 只构建镜像 `kxed-test-netfilter:local` | 黑洞用例与 `cargo xtask db-outage` 需要的 iptables 镜像 |

PostgreSQL、MySQL 与 TiDB 按用途分库：`kxed_task_test`（Task 与 Fly，Fly 只认这个库名）、`kxed_search_test`、`kxed_seaorm_test`、`kxed_auth_test`、`kxed_plugin_stack_test`、`kxed_bench`，各轮次可以并行。PostgreSQL 与 MySQL 的建库脚本只在数据卷首次初始化时执行，需要新库时先 `docker compose rm -sf pg` 再 `docker volume rm kxed-test_pg-data`（MySQL 同理），然后重新 `up`。

测试变量由 `cargo xtask services env` 从 `.env` 生成，输出 `export K='V'` 行。`--sql <pg|mysql|tidb>`（默认 `pg`）决定全部 SQL 测试变量，`--kv <redis|valkey>`（默认 `redis`）决定 `KXED_TEST_TASK_REDIS_URL` 与 `_CONTAINER`，`--bench <pg|mysql|redis|valkey>` 额外输出 `KXED_TASK_BENCH_DATABASE_URL`；检索引擎、session、netfilter 镜像与 `benchmark/` 的 `KXED_SURFACES_*`、`KXED_SATURATE_REDIS_URL` 每次都输出。只在子 shell 里使用，不要与 `cargo xtask gate` 共用同一个 shell：设置了 `KXED_TEST_TASK_DATABASE_URL` 后，gate 的 nextest 步会改连真实库。

```bash
( eval "$(cargo xtask services env --sql mysql --kv valkey)"; CARGO_TARGET_DIR=target/all-features cargo nextest run --profile sql --locked -p kxed-task --all-features --lib --test storage_sql -E 'binary(storage_sql) | (kind(lib) & test(/^storage::sql::transaction::(tests|cancel_tests|settlement_tests)::/))' )
```

Task SQL 轮次用 nextest 并发运行 `storage_sql` 与 lib 里读 `KXED_TEST_TASK_DATABASE_URL` 的 `storage::sql::transaction::tests`、`cancel_tests` 与 `settlement_tests`；其余 lib 用例不读这个变量，结果与 gate 的 SQLite 运行相同，不再重复。nextest 每个用例一个进程，`storage_sql` 进程内的 `DATABASE_SLOTS` 不再跨用例生效，同库并发由 `.config/nextest.toml` 中 `sql` profile 的 `task-sql` 测试组限制，gate 的 SQLite 运行不受此限。各进程同时首次建表是安全的：PostgreSQL 在迁移事务里取 advisory lock，MySQL 与 TiDB 用 `CREATE TABLE IF NOT EXISTS` 内联索引并在补列、补索引失败后复查目录，SQLite 每个用例用自己的临时文件。

| 轮次 | 生成参数 | 测试命令 |
|---|---|---|
| Task SQL | `--sql pg`，`--sql mysql` 各一轮 | `CARGO_TARGET_DIR=target/all-features cargo nextest run --profile sql --locked -p kxed-task --all-features --lib --test storage_sql -E 'binary(storage_sql) \| (kind(lib) & test(/^storage::sql::transaction::(tests\|cancel_tests\|settlement_tests)::/))'` |
| Task SQL 冻结 | `--sql pg`，`--sql mysql` 各一轮 | `cargo test --locked -p kxed-task --all-features --test storage_sql pause_consistency -- --include-ignored`；它会 `docker pause kxed-test-pg` 或 `kxed-test-mysql`，运行期间不并行其他轮次 |
| Task Redis/Valkey | `--kv redis`，`--kv valkey` 各一轮，每轮前重建 `task` profile | `cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1` |
| SeaORM | `--sql pg`、`mysql`、`tidb` | `cargo test --locked -p kxed-plugin-seaorm --features <postgres\|mysql> --test audit -- --ignored`（TiDB 用 `mysql`） |
| auth | `--sql pg`、`mysql`、`tidb` | `cargo test --locked -p kxed-plugin-auth --all-features --lib -- --ignored` |
| Fly | `--sql pg`、`mysql`、`tidb` | 见 [Fly README](plugins/livecell/fly/README.md) 的共享数据库验证 |
| Search 数据库与同步 | `--sql pg`、`mysql`、`tidb` | `cargo test --locked -p kxed-plugin-search --test search shared_database_contract -- --ignored` 与 `--test search shared_database_sync -- --ignored` |
| Search 外部引擎 | 任意，需启动 `search` profile | 见 [Search README](plugins/search/README.md#测试) 的引擎表 |
| session | 任意 | `cargo test --locked -p kxed-plugin-session --features redis -- --ignored` |
| plugin-stack | `--sql pg` | `cargo test --locked -p kxed-example-plugin-stack --test integration notes_schema -- --include-ignored` |
| benchmark 本机诊断 | `--bench <pg\|mysql\|redis\|valkey>` | 见 [benchmark README](benchmark/README.md)；正式验收仍按 AWS 参考环境 |

`cargo xtask db-outage` 自己创建并删除 `kxed-c4-*` 容器，`k8s-rolling` 自建 kind 集群，都不使用这里的服务。Lake 测试默认用本地 stub，真实 Lake 指向云服务。

## 部署和性能验证

Docker 或部署资产变化还要构建真实 image，并运行受影响 topology 的协议与退出测试：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
deploy/compose/smoke.sh n1
```

Compose 还可选择 `nginx`、`caddy`、`split` 或 `full-stack`。Gateway API schema 使用固定 v1.6.1 standard CRD；真实 Gateway runtime、Ingress、EC2 proxy 和 N=1 rollback 按对应部署 README 复现。

性能或 Fabric hot path 变化必须运行 release 门禁并保留原始输出，完整命令、覆盖范围与成功标记见 [性能与容量验收第 5 节](docs/BENCH.md#5-可重复运行命令)。

Resident 放置、租约、接管门控或 fence 变化必须包含 `kxed-resident-orchestrator`：它是唯一用 3 个真实进程覆盖 SIGSTOP 接管、SIGCONT 残留回收、SIGKILL 接管与 fence 单调的门禁，并在 `KXED__FABRIC__PSK` 下运行。

验收阈值由 [性能与容量验收](docs/BENCH.md) 维护。实际结果写入 [验收记录](docs/verification/README.md)，绑定 revision、工作树、机器、命令和原始输出。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。

## Pull request 证据

Pull request 描述必须列出行为变化、受影响合同、实际执行的命令与结果，并把未执行或缺少运行环境的项目标为 `UNKNOWN`。部分门禁失败时分别报告相关 `PASS` 与无关 `FAIL`，不能把整组描述成全绿。
