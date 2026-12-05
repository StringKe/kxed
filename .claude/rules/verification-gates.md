---
description: kxed 门禁顺序、依赖 advisory 成立条件和证据词汇
---
代码或可执行配置改动后、完成声明前至少运行 `cargo test --locked -p xtask` 和 `cargo xtask code-shape`。

## 执行门禁

- 完整入口是 `cargo xtask gate`，步骤顺序及命令由 `CONTRIBUTING.md` 的「本地门禁」维护，其中 `advisory` 步骤执行依赖 advisory 门禁，`browser-regression` 步骤用本机 Chrome 跑 Livecell 真实浏览器回归。
- gate 第一步 `msrv` 核对 `workspace.package.rust-version`、`rust-toolchain.toml` 的 `channel` 与 PATH 上 `rustc --version` 三者一致，后续编译步骤因此都在 `rust-version` 声明的版本上运行。`rust-toolchain.toml` 是唯一版本来源，xtask 不改写 `PATH` 与 `RUSTUP_TOOLCHAIN`；全局 mise 的 rust 版本覆盖它时这一步失败，修法是 `mise settings add idiomatic_version_file_enable_tools rust` 或删掉全局 rust 版本。
- gate 与 release 在第一步之前按计划内步骤检查前置工具（与 `cargo xtask doctor` 同一份清单）；gate 启动时清除全部 `KXED_TEST_*` 变量并打印清除清单，Task 存储用例在 SQLite 临时文件上运行；计划含 `cluster-smokes` 时先检查三个 smoke 的端口，`KXED_SMOKE_PORT_BASE` 可整体挪到另一段。`code-shape` 之后是 `manifest-check`（`[workspace.dependencies]` 登记的依赖成员必须 `workspace = true` 继承，并核对 crate 依赖方向，见 `docs/LAYOUT.md` 第 1 节）与 `docs-check`；`docs-check` 的规则清单见 `CONTRIBUTING.md` 的「文档维护」，包括目录树、链接锚点、补丁表与退场状态、feature 名、代码路径、指标与错误码、告警数、前置工具表、集群一致键表、散文引用的配置键、扩容指南的进程内数据面表、轮次命令副本与运维命令名及命令表，扫描范围含 `.claude/`。
- 发布 crate 或改动部署配置前另外运行 `cargo xtask release`（package、license、rustdoc、compose、deploy-static、deploy-template、k8s-runtime、perf-smoke），它不进入日常 gate。`k8s-runtime` 在 kind 上用 Envoy Gateway 与 Traefik 真实 controller 跑 app、split 与 N=1 rollback 的全协议路径，需要 docker、kind、kubectl、helm。`deploy-template` 照 `deploy/README.md`「打包自有应用」的默认组合（复制 `examples/hello`）与注册 `SecurityPlugin` 两条路径各建临时工程，用 `deploy/template/Dockerfile` 构建、运行并检查 `9090` 上的 `/readyz`，Docker Hub 镜像按 `KXED_SERVICES_REGISTRY` 走镜像源。`license` 用 `cargo deny check licenses` 按根 `deny.toml` 判定；`rustdoc` 以 `RUSTDOCFLAGS=-D warnings` 跑 `cargo doc`，只做 lint，HTML 不发布。日常 gate 不生成 rustdoc HTML。`perf-smoke` 在本机 release 构建上按同一轮比值对照宽松上限，判据见 `benchmark/docs/BENCH.md` 第 3.10 节。
- 日常静态检查、单测与 `0.0.x-alpha` 发布分别由 `.github/workflows/ci.yml`（`CI`）与 `.github/workflows/publish.yml`（`Publish`）托管执行；全量多后端与内核级故障注入收尾验证在本机由 `cargo xtask verify-all` 执行：依次跑 gate、release、bench、部署 smoke（按 HEAD 构建 image 后跑全部 Compose 拓扑、容器与 EC2 proxy smoke，再照 Dockerfile 模板构建并运行自有应用）、测试服务、真实库轮次、fuzz、reliability 与 readme-consumer（默认基于本地打包产物零补丁验证），不在首个失败处停止，结果写进本机被 git 忽略的 `docs/verification/`，有 FAIL 或 UNKNOWN 时非零退出；工作区不干净时拒绝运行，`--allow-dirty` 才放行并在记录里注明。
- 发布前在 Linux（root 或无密码 sudo）运行 `cargo xtask reliability`（C 系列、Resident 与 Task 分区的多进程场景）。缺条件的步骤记 UNKNOWN，整体以非零退出，UNKNOWN 不算 PASS。
- 首个失败处停止。修复后用 `cargo xtask gate --from <step>` 续跑，禁止从头重跑。`--only <step>` 运行单步，`--list` 查看步骤名。
- all-features 与 default features 共用默认 `target/`，两组中间产物按哈希并存；不带哈希的最终二进制（`target/debug/<bin>` 与 `target/debug/examples/<name>`）会被另一组重新链接，所以 `smoke-build` 与三个 smoke 之间不插入 all-features 构建；examples 与 guide-check 并发运行（`examples-and-guides`），三个 smoke 由 `smoke-build` 先构建再并发运行（`cluster-smokes`），子步骤可用 `--only` 单独运行。
- `rpc-targets` 对 `kxed-example-rpc-clients` 的 `/openapi.json` 另跑固定版本的 `npx @redocly/cli lint`，配置是 `tools/xtask/assets/redocly.yaml`；`npx` 与其他前置工具一样由 `cargo xtask doctor` 检查。
- 同一轮工作中，昂贵的完整 clippy、test 和 example check 由最终接线环节统一运行一次。中间修改按需运行局部 check 与行为测试，避免提前执行后因后续修改失效。
- gate 的 `test-build` 步用 `cargo nextest run --no-run` 加同一组构建参数（不含 `--no-fail-fast`）只构建测试，`test` 步再运行 `cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features`，一次给出全部失败清单；nextest 不跑 doctest，rustdoc 示例由 `doctest` 步骤验证。
- `target/` 是可重建缓存。只有一个 `target/`，另有 guide-check、package-consumers 两个独立 workspace 的构建目录、`fuzz/target` 与 loom 步骤的 `target/loom`；升级 `rust-toolchain.toml` 后或占用过大时直接 `cargo clean`（或删除 `target/debug/incremental`），接受一次全量重编。不为临时实验或 worktree 新建 `CARGO_TARGET_DIR`，不为加速一轮验证修改 debug profile。
- `desktop/` 是 Tauri 2 的独立 workspace，gate 的 `desktop-check`（紧跟 `fuzz-check`）核对 `desktop/Cargo.lock` 与根锁一致，并在 `desktop/` 里跑 fmt、clippy、test 与 `cargo deny check advisories`（`desktop/deny.toml` 只看 macOS 与 Windows 依赖图，不开 ignore）。改根 `Cargo.lock` 时同时运行 `cargo xtask desktop lock` 并提交 `desktop/Cargo.lock`。
- Windows 只保证编译：gate 的 `windows-check`（紧跟 `desktop-check`）经 `cargo xwin check` 对 `x86_64-pc-windows-msvc` 检查 `kxed-core`、`kxed-runtime` 的 `procedure-client`、`kxed` 的默认与 `livecell-fly` 加 `object-store` 两组 feature，以及 `desktop/` workspace，不含 benchmark crate。
- gate 的 `loom`（紧跟 `windows-check`）以 `RUSTFLAGS="--cfg kxed_loom"`、`LOOM_MAX_PREEMPTIONS=3` 按成员逐个运行声明了 loom 依赖的成员的 `loom_model` 用例，成员清单与用例数基线在 `tools/xtask/src/gate/loom.rs` 的 `BASELINE`，成员掉出清单、少跑或漏跑都判 FAIL；写法见 `testing-contract` 的 loom 一节。它的构建目录固定为 `target/loom`，是「只有一个 `target/`」的例外：`RUSTFLAGS` 不同的构建会让共用目录里的依赖产物失效，与默认 `target/` 共用就要来回全量重编。
- fuzz 运行不进日常 gate，入口是本机的 `cargo xtask fuzz run`；gate 只有 `fuzz-check`，核对 `fuzz/Cargo.lock` 与根锁一致、fuzz workspace 的 rustfmt 格式（根 `fmt` 步不覆盖它），并在 `fuzz/rust-toolchain.toml` 固定的 nightly 上 `cargo check` fuzz workspace。改根 `Cargo.lock` 时同时运行 `cargo xtask fuzz lock` 并提交 `fuzz/Cargo.lock`，否则 `fuzz-check` FAIL。

## 额外触发

部署变化使用 `deploy-verify` skill；性能或 Fabric 变化使用 `bench-gate` skill。

本地测试服务由仓库根 `compose.yaml` 提供，启动命令与轮次表见 `CONTRIBUTING.md` 的「本地测试服务」。真实库轮次的统一入口是 `cargo xtask services rounds`（`--sql <pg|mysql|tidb>`、`--kv <redis|valkey>`、`--s3 rustfs`、`--only <round>`、`--affected <rev>`、`--list`），它为每一轮自己生成测试变量，轮次以 `tools/xtask/src/services/rounds/mod.rs`、命令以 `tools/xtask/src/services/commands.rs`、触发路径以同目录 `affected.rs` 为准。收口时用 `--affected <上一次收口的 revision> --list` 选出受影响的轮次；汇报逐轮列出全部轮次，受影响而没跑的记 UNKNOWN，不受影响的记 SKIP，各写理由。手工调试单个用例时才用 `cargo xtask services env` 生成变量，只在子 shell 里 `eval`，不与 gate 共用 shell。

Task 持久化变化还要分别使用专用 PostgreSQL、MySQL 和 TiDB 测试库：运行 `cargo xtask services rounds --sql pg --only task-sql`、`--sql mysql --only task-sql` 与 `--sql tidb --only task-sql`，冻结用例另跑 `--only task-sql-pause`，服务器时钟跳变另跑 `--only task-sql-clock`（faketime 库镜像），连接回池黑洞另跑 `--only task-sql-blackhole`（netfilter 镜像）；这三轮在 pg、mysql 与 tidb 上运行，镜像先用 `docker compose --profile tools build netfilter valkey-faketime redis-faketime postgres-faketime mysql-faketime tidb-faketime` 构建。

`task-sql` 轮次的命令是 `cargo nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --lib --test task_storage_sql -E '(<基础筛选>) & !(<本后端排除项>)'`，基础筛选是 `(binary(task_storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) | (kind(lib) & test(/^task::storage::sql::transaction::tests::/))`。

只适用于部分后端的用例在其他后端上 panic，不打印 SKIP 后通过；各后端的排除项由 `commands.rs` 的 `task_sql_filter` 生成，清单见 `CONTRIBUTING.md`。本文与 `CONTRIBUTING.md` 里的 `task-sql`、`task-kv` 命令是 `commands.rs` 的副本，由 `docs-check` 逐字核对，改命令只改 `commands.rs`。只在一种后端上成立的用例以后端名开头（`sqlite_`、`postgres_`、`mysql_`），轮次按前缀排除。workspace 默认只覆盖 SQLite，缺少后端时该项记 UNKNOWN。

Redis/Valkey 适配器变化还要分别运行两个专用后端：`cargo xtask services rounds --kv redis` 与 `--kv valkey`。`task-kv` 轮次先用 `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` 重建容器，再分两批运行 `cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`：第一批跳过、第二批只选 `commands.rs` 的 `TASK_KV_CONTAINER_FAULTS` 所列的容器故障模块。容器需使用 AOF `always` 和 `noeviction`；套件包含服务器重启，只允许使用本轮创建的专用容器。

Session SQL store 或 `session.backend = "database"` 变化运行 `cargo xtask services rounds --sql <pg|mysql|tidb> --only session-sql`：只开所测后端的 `task-postgres` 或 `task-mysql` feature，两个独立 store 实例共用一张表。Livecell 对象存储上传变化运行 `--s3 rustfs --only upload-s3`，需要 `.env` 的 `KXED_SERVICES_S3_SECRET_KEY`。

## 依赖 advisory

`advisory` 步骤以 `cargo audit --deny warnings` 审计三份锁：根 `Cargo.lock`、`fuzz/Cargo.lock`，以及按 `third_party/` 补丁的上游名与版本合成的 `target/advisory/third-party.lock`。三份都不带 ignore，vulnerability、unmaintained、unsound 与 yanked 一律 FAIL；补丁所基于的上游版本有 advisory 时升级到上游修复版并删除补丁，不开 ignore。第四份 `desktop/Cargo.lock` 由 `desktop-check` 以 `cargo deny check advisories` 审计，同样不开 ignore。命令与依据见 `SECURITY.md` 和 `CONTRIBUTING.md`。

## 证据

PASS 表示已测通过，FAIL 表示已测失败，SKIP 表示不适用，UNKNOWN 表示缺少验证。部分失败分别报告，不混写全绿。预算和阈值保存在 `benchmark/docs/BENCH.md`，各场景最近一次的实测数字在 `docs/PERFORMANCE.md`；历史结果不能证明当前 HEAD。
