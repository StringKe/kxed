# 2026-10-07 本机 e3868034 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `e386803459ecbd669350ddb5f4c485638be74734` |
| 命令 | `cargo xtask verify-all --skip reliability` |
| 总耗时 | 4442s |
| 结论 | 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 115，FAIL 2，UNKNOWN 1，SKIP 1 |

## 工具版本

| 工具 | 版本 |
| --- | --- |
| rustc | rustc 1.98.1 (48a229cea 2026-09-01) |
| cargo | cargo 1.98.1 (797e8a9bc 2026-08-05) |
| cargo-nextest | cargo-nextest 0.9.143 (60fa45f63 2026-08-04) |
| cargo-audit | cargo-audit-audit 0.22.2 |
| cargo-deny | cargo-deny 0.20.2 |
| cargo-fuzz | cargo-fuzz 0.13.2 |
| vp | vp v0.3.0 |
| docker | 29.4.0 |
| uname | Darwin 27.0.0 arm64 |

## 镜像

| 镜像 | 本机 ID |
| --- | --- |
| `kxed-test-mysql-faketime:local` | `sha256:da1ab15453c1ae83b85f1bf5f5d101d3a3420ed5e6713904af089fd1810d0891` |
| `kxed-test-netfilter:local` | `sha256:32b8be046f00c7960e43ecf37cadb63624f5888a1478d018daec3c91905fa44d` |
| `kxed-test-postgres-faketime:local` | `sha256:5ad497fd469451d692001804f29e9f5da20fb23e1492464147494825083b5212` |
| `kxed-test-valkey-faketime:local` | `sha256:832ca55bcc477313b04ba3f0ff1a51c87e5198d0cbf3c2c9c020c9b377385efa` |
| `pkg.sup-any.com/dockerhub/library/mysql:8.4.11` | `sha256:6ea90827b1100f8f2ae306a539f86d2c264a26ed435a2a9f75551dd5c3aeb242` |
| `pkg.sup-any.com/dockerhub/library/postgres:18.6-alpine` | `sha256:77f585114c32fbca283dc835b0596f4e52b51b4c6662d7810b2f4084f60a1873` |
| `pkg.sup-any.com/dockerhub/library/redis:8.10.1-alpine` | `sha256:ef216d85ec44f4fdf7c0e6df2d1757a4734ed32fbb278cabd3181b5a27353b79` |
| `pkg.sup-any.com/dockerhub/pingcap/tidb:v8.5.8` | `sha256:df168c764bf2dfdb166dc37a5c3b0e210d29d5f3ab2d33317fd0fdf7b32037f5` |
| `pkg.sup-any.com/dockerhub/rustfs/rustfs:1.0.1` | `sha256:1803faef57627e2d9c2e7d89d655d712ddded5389040054987163043fecb6a3c` |
| `pkg.sup-any.com/dockerhub/valkey/valkey:9.0.4-alpine` | `sha256:107b203169a20ef7c87548c157f4e4a833dbbbd20fefd3a26740b7f98ac80216` |

## gate

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | msrv | 0s |  | `cargo xtask gate --only msrv` |
| PASS | fmt | 2s |  | `cargo xtask gate --only fmt` |
| PASS | xtask-test | 5s |  | `cargo xtask gate --only xtask-test` |
| PASS | code-shape | 0s |  | `cargo xtask gate --only code-shape` |
| PASS | manifest-check | 0s |  | `cargo xtask gate --only manifest-check` |
| PASS | docs-check | 4s |  | `cargo xtask gate --only docs-check` |
| PASS | advisory | 5s |  | `cargo xtask gate --only advisory` |
| PASS | fuzz-check | 0s |  | `cargo xtask gate --only fuzz-check` |
| PASS | clippy | 15s |  | `cargo xtask gate --only clippy` |
| PASS | test-build | 36s |  | `cargo xtask gate --only test-build` |
| PASS | test | 74s |  | `cargo xtask gate --only test` |
| PASS | doctest | 20s |  | `cargo xtask gate --only doctest` |
| PASS | examples-and-guides | 96s |  | `cargo xtask gate --only examples-and-guides` |
| PASS | browser-check | 1s |  | `cargo xtask gate --only browser-check` |
| PASS | browser-test | 6s |  | `cargo xtask gate --only browser-test` |
| PASS | browser-bundle | 0s |  | `cargo xtask gate --only browser-bundle` |
| PASS | browser-assets-clean | 0s |  | `cargo xtask gate --only browser-assets-clean` |
| PASS | smoke-build | 1s |  | `cargo xtask gate --only smoke-build` |
| PASS | cluster-smokes | 26s |  | `cargo xtask gate --only cluster-smokes` |
| PASS | browser-regression | 29s |  | `cargo xtask gate --only browser-regression` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | package | 107s |  | `cargo xtask release --only package` |
| PASS | license | 1s |  | `cargo xtask release --only license` |
| PASS | rustdoc | 63s |  | `cargo xtask release --only rustdoc` |
| PASS | compose | 2s |  | `cargo xtask release --only compose` |
| PASS | deploy-static | 18s |  | `cargo xtask release --only deploy-static` |
| PASS | perf-smoke | 627s |  | `cargo xtask release --only perf-smoke` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | build | 22s |  | `cargo build --locked --release -p kxed-bench --bins` |
| PASS | kxed-gates | 58s | GATES PASS | `./target/release/kxed-gates` |
| PASS | kxed-orchestrator N=10 | 17s | ORCH PASS | `KXED_N=10 ./target/release/kxed-orchestrator` |
| PASS | kxed-surfaces N=1 | 653s | SURFACES PASS | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| UNKNOWN | kxed-surfaces N=1 floors | 0s | N=1 throughput floors are calibrated on the AWS reference profile (docs/BENCH.md 3.9); this placement printed SURFACES THRESHOLDS UNKNOWN, so the PASS row covers correctness, overload recovery and budgets only | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| PASS | kxed-saturate run 1 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| FAIL | kxed-saturate run 2 | 250s | SAT L49-search accepted=835742 rejected=128446 p50_us=113 p99_us=22070 p999_us=208215 mem_base=12501592 mem_early_max=41566832 mem_late_max=41697904 mem_quarter_medians=25592432/38470256/40944240/40977008 mem_after=41108080 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL; SAT L49-search FAIL 8 unexpected load errors, first: update: Query Error: error returned from database: (code... | `./target/release/kxed-saturate L17 L49-search` |
| FAIL | kxed-saturate run 3 | 250s | SAT L49-search accepted=835540 rejected=128646 p50_us=113 p99_us=22070 p999_us=208215 mem_base=13189720 mem_early_max=42566256 mem_late_max=44761712 mem_quarter_medians=28885616/38896240/44237424/43139696 mem_after=42582640 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL; SAT L49-search FAIL 2 unexpected load errors, first: update: Query Error: error returned from database: (code... | `./target/release/kxed-saturate L17 L49-search` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | image | 55s |  | `cargo xtask verify-all --only deploy` |
| PASS | compose-n1 | 8s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh n1` |
| PASS | compose-nginx | 36s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh nginx` |
| PASS | compose-caddy | 21s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh caddy` |
| PASS | compose-split | 19s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh split` |
| PASS | compose-full-stack | 44s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh full-stack` |
| PASS | container | 1s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/container-smoke.sh` |
| PASS | ec2-proxy | 20s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/ec2-proxy-smoke.sh` |

## services-up

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | tool images | 1s |  | `docker compose --profile tools build netfilter valkey-faketime postgres-faketime mysql-faketime` |
| PASS | services | 22s |  | `docker compose --profile storage --profile search --profile tidb up --detach --wait pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |
| PASS | rustfs bucket | 1s |  | `docker compose --profile storage run --rm rustfs-init` |
| PASS | tidb databases | 1s |  | `docker compose --profile tidb run --rm tidb-init` |

## rounds

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | task-sql pg | 64s |  | `cargo xtask services rounds --only task-sql --sql pg` |
| PASS | task-sql mysql | 51s |  | `cargo xtask services rounds --only task-sql --sql mysql` |
| PASS | task-sql tidb | 53s |  | `cargo xtask services rounds --only task-sql --sql tidb` |
| PASS | task-sql-pause pg | 55s |  | `cargo xtask services rounds --only task-sql-pause --sql pg` |
| PASS | task-sql-pause mysql | 56s |  | `cargo xtask services rounds --only task-sql-pause --sql mysql` |
| PASS | task-sql-clock pg | 5s |  | `cargo xtask services rounds --only task-sql-clock --sql pg` |
| PASS | task-sql-clock mysql | 8s |  | `cargo xtask services rounds --only task-sql-clock --sql mysql` |
| PASS | task-sql-blackhole pg | 9s |  | `cargo xtask services rounds --only task-sql-blackhole --sql pg` |
| PASS | task-sql-blackhole mysql | 15s |  | `cargo xtask services rounds --only task-sql-blackhole --sql mysql` |
| PASS | seaorm pg | 5s |  | `cargo xtask services rounds --only seaorm --sql pg` |
| PASS | seaorm mysql | 4s |  | `cargo xtask services rounds --only seaorm --sql mysql` |
| PASS | seaorm tidb | 3s |  | `cargo xtask services rounds --only seaorm --sql tidb` |
| PASS | auth pg | 9s |  | `cargo xtask services rounds --only auth --sql pg` |
| PASS | auth mysql | 3s |  | `cargo xtask services rounds --only auth --sql mysql` |
| PASS | auth tidb | 3s |  | `cargo xtask services rounds --only auth --sql tidb` |
| PASS | fly pg | 4s |  | `cargo xtask services rounds --only fly --sql pg` |
| PASS | fly mysql | 7s |  | `cargo xtask services rounds --only fly --sql mysql` |
| PASS | fly tidb | 7s |  | `cargo xtask services rounds --only fly --sql tidb` |
| PASS | session-sql pg | 3s |  | `cargo xtask services rounds --only session-sql --sql pg` |
| PASS | session-sql mysql | 2s |  | `cargo xtask services rounds --only session-sql --sql mysql` |
| PASS | session-sql tidb | 0s |  | `cargo xtask services rounds --only session-sql --sql tidb` |
| PASS | search-db pg | 7s |  | `cargo xtask services rounds --only search-db --sql pg` |
| PASS | search-db mysql | 22s |  | `cargo xtask services rounds --only search-db --sql mysql` |
| PASS | search-db tidb | 37s |  | `cargo xtask services rounds --only search-db --sql tidb` |
| PASS | search-sync pg | 30s |  | `cargo xtask services rounds --only search-sync --sql pg` |
| PASS | search-sync mysql | 27s |  | `cargo xtask services rounds --only search-sync --sql mysql` |
| PASS | search-sync tidb | 28s |  | `cargo xtask services rounds --only search-sync --sql tidb` |
| PASS | session pg | 4s |  | `cargo xtask services rounds --only session --sql pg` |
| PASS | redis pg | 2s |  | `cargo xtask services rounds --only redis --sql pg` |
| PASS | security-shared pg | 2s |  | `cargo xtask services rounds --only security-shared --sql pg` |
| PASS | plugin-stack pg | 9s |  | `cargo xtask services rounds --only plugin-stack --sql pg` |
| PASS | task-kv redis | 294s |  | `cargo xtask services rounds --only task-kv --kv redis` |
| PASS | task-kv valkey | 283s |  | `cargo xtask services rounds --only task-kv --kv valkey` |
| PASS | cache redis | 13s |  | `cargo xtask services rounds --only cache --kv redis` |
| PASS | cache valkey | 10s |  | `cargo xtask services rounds --only cache --kv valkey` |
| PASS | upload-s3 rustfs | 6s |  | `cargo xtask services rounds --only upload-s3 --s3 rustfs` |
| PASS | search-engines pg | 28s |  | `cargo xtask services rounds --only search-engines --sql pg` |
| PASS | redis-cluster pg | 34s |  | `cargo xtask services rounds --only redis-cluster --sql pg` |
| PASS | redis-sentinel pg | 36s |  | `cargo xtask services rounds --only redis-sentinel --sql pg` |
| PASS | services stop | 3s |  | `docker compose --profile storage --profile search --profile tidb stop pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | fuzz app_err_wire | 62s | app_err_wire execs=281244 cov=246 corp=146 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/app_err_wire.log | `cargo xtask fuzz run --seconds 60 --target app_err_wire` |
| PASS | fuzz canonical_path | 62s | canonical_path execs=278797 cov=142 corp=111 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/canonical_path.log | `cargo xtask fuzz run --seconds 60 --target canonical_path` |
| PASS | fuzz config_values | 63s | config_values execs=275048 cov=1680 corp=882 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/config_values.log | `cargo xtask fuzz run --seconds 60 --target config_values` |
| PASS | fuzz event_frame | 62s | event_frame execs=284006 cov=119 corp=49 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/event_frame.log | `cargo xtask fuzz run --seconds 60 --target event_frame` |
| PASS | fuzz fabric_frame | 63s | fabric_frame execs=1814510 cov=253 corp=85 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_frame.log | `cargo xtask fuzz run --seconds 60 --target fabric_frame` |
| PASS | fuzz fabric_gossip | 63s | fabric_gossip execs=977515 cov=266 corp=264 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip` |
| PASS | fuzz fabric_gossip_values | 62s | fabric_gossip_values execs=1395506 cov=432 corp=636 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip_values.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip_values` |
| PASS | fuzz fabric_handshake | 63s | fabric_handshake execs=1679610 cov=361 corp=9 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_handshake.log | `cargo xtask fuzz run --seconds 60 --target fabric_handshake` |
| PASS | fuzz fabric_hello | 63s | fabric_hello execs=1832828 cov=54 corp=15 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_hello.log | `cargo xtask fuzz run --seconds 60 --target fabric_hello` |
| PASS | fuzz fabric_record | 62s | fabric_record execs=1678920 cov=613 corp=219 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_record.log | `cargo xtask fuzz run --seconds 60 --target fabric_record` |
| PASS | fuzz fly_account_form | 62s | fly_account_form execs=147243 cov=1300 corp=231 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_account_form.log | `cargo xtask fuzz run --seconds 60 --target fly_account_form` |
| PASS | fuzz fly_record_key | 62s | fly_record_key execs=276910 cov=788 corp=582 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_record_key.log | `cargo xtask fuzz run --seconds 60 --target fly_record_key` |
| PASS | fuzz fly_table_cursor | 62s | fly_table_cursor execs=723325 cov=2359 corp=1021 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target fly_table_cursor` |
| PASS | fuzz forwarded_headers | 62s | forwarded_headers execs=273617 cov=317 corp=333 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/forwarded_headers.log | `cargo xtask fuzz run --seconds 60 --target forwarded_headers` |
| PASS | fuzz grpc_message_limit | 62s | grpc_message_limit execs=280371 cov=55 corp=37 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/grpc_message_limit.log | `cargo xtask fuzz run --seconds 60 --target grpc_message_limit` |
| PASS | fuzz http_headers | 62s | http_headers execs=267817 cov=1600 corp=1134 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/http_headers.log | `cargo xtask fuzz run --seconds 60 --target http_headers` |
| PASS | fuzz livecell_client_message | 62s | livecell_client_message execs=274626 cov=1682 corp=1171 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_client_message.log | `cargo xtask fuzz run --seconds 60 --target livecell_client_message` |
| PASS | fuzz livecell_forward_wire | 62s | livecell_forward_wire execs=441778 cov=2976 corp=2585 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_forward_wire.log | `cargo xtask fuzz run --seconds 60 --target livecell_forward_wire` |
| PASS | fuzz livecell_locale | 62s | livecell_locale execs=249832 cov=1381 corp=1437 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_locale.log | `cargo xtask fuzz run --seconds 60 --target livecell_locale` |
| PASS | fuzz livecell_relay_markup | 62s | livecell_relay_markup execs=411812 cov=316 corp=690 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_relay_markup.log | `cargo xtask fuzz run --seconds 60 --target livecell_relay_markup` |
| PASS | fuzz livecell_upload_headers | 62s | livecell_upload_headers execs=361496 cov=448 corp=398 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_headers.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_headers` |
| PASS | fuzz presence_client_frame | 62s | presence_client_frame execs=263658 cov=141 corp=56 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/presence_client_frame.log | `cargo xtask fuzz run --seconds 60 --target presence_client_frame` |
| PASS | fuzz resident_wire | 62s | resident_wire execs=263667 cov=299 corp=163 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/resident_wire.log | `cargo xtask fuzz run --seconds 60 --target resident_wire` |
| PASS | fuzz sdui_markdown | 62s | sdui_markdown execs=230790 cov=3703 corp=4133 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_markdown.log | `cargo xtask fuzz run --seconds 60 --target sdui_markdown` |
| PASS | fuzz sdui_query_text | 62s | sdui_query_text execs=246250 cov=1418 corp=909 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_query_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_query_text` |
| PASS | fuzz sdui_rich_text | 62s | sdui_rich_text execs=214873 cov=4131 corp=3276 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_rich_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_rich_text` |
| PASS | fuzz sdui_table_cursor | 62s | sdui_table_cursor execs=255343 cov=1345 corp=814 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target sdui_table_cursor` |
| PASS | fuzz session_record | 62s | session_record execs=275860 cov=1834 corp=1458 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/session_record.log | `cargo xtask fuzz run --seconds 60 --target session_record` |
| PASS | fuzz task_control_wire | 62s | task_control_wire execs=835074 cov=1295 corp=937 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_control_wire.log | `cargo xtask fuzz run --seconds 60 --target task_control_wire` |
| PASS | fuzz task_remote_request | 62s | task_remote_request execs=842876 cov=793 corp=613 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_remote_request.log | `cargo xtask fuzz run --seconds 60 --target task_remote_request` |
| PASS | fuzz task_stored_record | 62s | task_stored_record execs=823229 cov=2323 corp=1102 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_stored_record.log | `cargo xtask fuzz run --seconds 60 --target task_stored_record` |
| PASS | fuzz tcp_length_prefix | 62s | tcp_length_prefix execs=281792 cov=131 corp=51 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/tcp_length_prefix.log | `cargo xtask fuzz run --seconds 60 --target tcp_length_prefix` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## perf-smoke 明细

| 结论 | 项 | 实测 | 上限 | 口径 |
| --- | --- | ---: | ---: | --- |
| PASS | B1 | 0.0235 | 0.0437 | B0 host round trip / B1 |
| PASS | B2 | 1.3359 | 1.99 | B0 host round trip / B2 |
| PASS | B3 | 0.0682 | 0.0972 | B0 host round trip / B3 |
| PASS | F1 | 0.5828 | 0.936 | B0 host round trip / F1 |
| PASS | F1d | 63.4261 | 80.3 | F1 memory Task / F1d SQLite Task |
| PASS | S2-16K | 1.3916 | 2.343 | TCP / Fabric 16384B window 32 |
| PASS | S1 | 4.8960 | 8.449 | tokio / kxed |
| PASS | S2 | 0.6088 | 1.615 | tokio / kxed |
| PASS | S3 | 1.1097 | 1.636 | axum / kxed |
| PASS | S5 | 1.1068 | 1.611 | axum / kxed |
| PASS | S7 | 1.0673 | 1.659 | tokio / kxed |
| PASS | S10 | 1.2770 | 2 | tokio / kxed |
| PASS | S15 | 2.4309 | 4.127 | tokio / kxed |
| PASS | kxed-gates run 1 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 2 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 3 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | S16 cpu_us_per_op | 65.14 | 75.00 | SURFACE_BUDGET median |
| PASS | S16 morph_bytes_per_event | 326.57 | 359.00 | SURFACE_BUDGET median |

## bench 明细：kxed-gates

```text
B0 host_round_trip=1.459e5/s latency=6.9us INFO-only bare-tokio-baseline
B1 4.436e6 tell/s
B2 1.046e5 ask/s
B3 2.382e6 tell/s
B4 observed=true accepted=255 latency=0.1us
B4b true
F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins=11
F1 storage=memory immediate_tasks=8192 rate=2.439e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=4.978e3/s
F2 delayed_tasks=512 admit=1.011e4/s cancel=6.205e3/s due_latency=70386.2us
F3 durable_map_reduce_partitions=512 rate=8.135e2/s max_inflight=16 per_root_max=[8, 8, 4] cancelled_completed=4
FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started=1 cancel_requests=514 local_routes=8709 remote_routes=0
FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8
CAPACITY_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9}],"launcher":"local","launcher_settings":null,"levels":[1,2,4,8,10],"start_delay_ms":750,"trials":3}
CAP N=1 trials=3 workers=1 http=31642 http_ratio=1.000 tell=2898285 tell_ratio=1.000 cpu=426360320 cpu_ratio=1.000 ask=29528 ask_ratio=1.000 min_worker_http=31224 min_worker_tell=2828135 min_worker_cpu=424111616 min_worker_ask=29096
CAP N=2 trials=3 workers=2 http=45889 http_ratio=1.450 tell=5890510 tell_ratio=2.032 cpu=849776384 cpu_ratio=1.993 ask=56425 ask_ratio=1.911 min_worker_http=22697 min_worker_tell=2906653 min_worker_cpu=423823616 min_worker_ask=27924
CAP N=4 trials=3 workers=4 http=68730 http_ratio=2.172 tell=12179511 tell_ratio=4.202 cpu=1677111552 cpu_ratio=3.934 ask=97834 ask_ratio=3.313 min_worker_http=15751 min_worker_tell=2980859 min_worker_cpu=414099200 min_worker_ask=23803
CAP N=8 trials=3 workers=8 http=64638 http_ratio=2.043 tell=20411410 tell_ratio=7.043 cpu=3346186496 cpu_ratio=7.848 ask=166520 ask_ratio=5.639 min_worker_http=3202 min_worker_tell=1033202 min_worker_cpu=322955520 min_worker_ask=14833
CAP N=10 trials=3 workers=10 http=69390 http_ratio=2.193 tell=27903954 tell_ratio=9.628 cpu=4224240640 cpu_ratio=9.908 ask=170136 ask_ratio=5.762 min_worker_http=5754 min_worker_tell=2544524 min_worker_cpu=415184384 min_worker_ask=16575
CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials=3 median
GATES PASS
```

## bench 明细：kxed-orchestrator N=10

```text
ORCH_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9},{"cpuset":null,"host":"127.0.0.1","index":10}],"late_nodes":2,"late_slots":1,"launcher":"local","launcher_settings":null,"nodes":10,"startup_allowance_ms":0,"startup_allowance_scope":"announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged"}
O1 1677ms
O1b sessions=9
O2 ok=1542681 busy=3917286 errors=0 received_delta=1542681 max_busy=78us
O3 ok=100972 busy=0 errors=0 p50=150us p99=341us
O1c 1753ms
O4s 26ms
O4 3261ms
O4u before_ok=1 holder_delta=1 after_no_route=1 routes_after=0
O5 ok=972869 errors=0 received_delta=972869
O4b 3990ms
O6 24ms
ORCH PASS
```

## bench 明细：kxed-surfaces N=1

```text
SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":118272.02501055424,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":128307.94506795007,"mode":"jwt","n":1,"ratio_vs_kxed":1.084854555052222,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":139313.97042602324,"mode":"plain","n":1,"ratio_vs_kxed":1.177911432678956,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S4","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":14946.145116133435,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":14906.491663284698,"mode":"axum","n":1,"ratio_vs_kxed":0.997346911023503,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S6","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":148245.5430396546,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":149390.05649956394,"mode":"tokio","n":1,"ratio_vs_kxed":1.0077203903499694,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S8","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":92527.76183837179,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S9","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":6866.175111327047,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":65359.36768138777,"mode":"memory","n":1,"ratio_vs_kxed":9.519035943835048,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":477179.1407964056,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S13","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":1793546.4266703683,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":1999827.1308235305,"mode":"moka","n":1,"ratio_vs_kxed":1.1150127485331462,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S17","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":13348.486622541968,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":14863.342327799903,"mode":"sea-orm","n":1,"ratio_vs_kxed":1.113485202337451,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S19","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":3036.6619065029354,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S24"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"sort_server_us","median":5368.464585652174,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"page_server_us","median":5339.943445074106,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"filter_server_us","median":5299.707649912587,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106500.0,"key":"sort_bytes","median":70672.5004347826,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106800.0,"key":"page_bytes","median":70915.92160437557,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106600.0,"key":"filter_bytes","median":70700.56080790718,"surface":"S24","verdict":"PASS"}
SURFACES THRESHOLDS UNKNOWN
SURFACES PASS
```

## bench 明细：kxed-saturate run 1

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3637776 mem_early_max=12911168 mem_late_max=11223616 mem_quarter_medians=12829248/11190848/11207232/11125312 mem_after=10863168 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1065612 rejected=162144 p50_us=113 p99_us=22070 p999_us=155373 mem_base=12993112 mem_early_max=42582640 mem_late_max=41583216 mem_quarter_medians=30409328/41009776/40256112/41321072 mem_after=41321072 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 2

```text
SAT L17 accepted=560 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3588624 mem_early_max=12927552 mem_late_max=12075584 mem_quarter_medians=12878400/12075584/12075584/11354688 mem_after=10453568 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=835742 rejected=128446 p50_us=113 p99_us=22070 p999_us=208215 mem_base=12501592 mem_early_max=41566832 mem_late_max=41697904 mem_quarter_medians=25592432/38470256/40944240/40977008 mem_after=41108080 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL
SAT L49-search FAIL 8 unexpected load errors, first: update: Query Error: error returned from database: (code: 5) database is locked
```

## bench 明细：kxed-saturate run 3

```text
SAT L17 accepted=563 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3654160 mem_early_max=12993088 mem_late_max=11731520 mem_quarter_medians=12943936/11616832/11665984/11158080 mem_after=11043392 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=835540 rejected=128646 p50_us=113 p99_us=22070 p999_us=208215 mem_base=13189720 mem_early_max=42566256 mem_late_max=44761712 mem_quarter_medians=28885616/38896240/44237424/43139696 mem_after=42582640 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL
SAT L49-search FAIL 2 unexpected load errors, first: update: Query Error: error returned from database: (code: 5) database is locked
```
