# 2026-10-08 本机 5acc4b23 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `5acc4b23a6418918245aafe82c57fa7e32cfc497` |
| 命令 | `cargo xtask verify-all --skip reliability` |
| 总耗时 | 4223s |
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
| `kxed-test-mysql-faketime:local` | `sha256:2336c1d25b330e6f926d830e76a6645e1035f7bd386070717503306161d21f95` |
| `kxed-test-netfilter:local` | `sha256:8798709f1cfe29e5280cc823cf7af2dd2cf7fd0d3650bf78e120da0708f1d774` |
| `kxed-test-postgres-faketime:local` | `sha256:ac4a4114fd75fc37cc9754cc1ea6d60934794dc1797cd41707ce87d24db0786e` |
| `kxed-test-valkey-faketime:local` | `sha256:2ad457594bd3356fd09f716415e8101228f5531035b8a51ae79e423e38e33c86` |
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
| PASS | xtask-test | 3s |  | `cargo xtask gate --only xtask-test` |
| PASS | code-shape | 0s |  | `cargo xtask gate --only code-shape` |
| PASS | manifest-check | 0s |  | `cargo xtask gate --only manifest-check` |
| PASS | docs-check | 5s |  | `cargo xtask gate --only docs-check` |
| PASS | advisory | 6s |  | `cargo xtask gate --only advisory` |
| PASS | fuzz-check | 0s |  | `cargo xtask gate --only fuzz-check` |
| PASS | clippy | 1s |  | `cargo xtask gate --only clippy` |
| PASS | test-build | 1s |  | `cargo xtask gate --only test-build` |
| PASS | test | 74s |  | `cargo xtask gate --only test` |
| PASS | doctest | 9s |  | `cargo xtask gate --only doctest` |
| PASS | examples-and-guides | 61s |  | `cargo xtask gate --only examples-and-guides` |
| PASS | browser-check | 1s |  | `cargo xtask gate --only browser-check` |
| PASS | browser-test | 6s |  | `cargo xtask gate --only browser-test` |
| PASS | browser-bundle | 0s |  | `cargo xtask gate --only browser-bundle` |
| PASS | browser-assets-clean | 0s |  | `cargo xtask gate --only browser-assets-clean` |
| PASS | smoke-build | 1s |  | `cargo xtask gate --only smoke-build` |
| PASS | cluster-smokes | 26s |  | `cargo xtask gate --only cluster-smokes` |
| PASS | browser-regression | 25s |  | `cargo xtask gate --only browser-regression` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | package | 127s |  | `cargo xtask release --only package` |
| PASS | license | 1s |  | `cargo xtask release --only license` |
| PASS | rustdoc | 28s |  | `cargo xtask release --only rustdoc` |
| PASS | compose | 2s |  | `cargo xtask release --only compose` |
| PASS | deploy-static | 13s |  | `cargo xtask release --only deploy-static` |
| FAIL | perf-smoke | 604s | perf-smoke FAIL: kxed-surfaces did not print SURFACES PASS | `cargo xtask release --only perf-smoke` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | build | 20s |  | `cargo build --locked --release -p kxed-bench --bins` |
| PASS | kxed-gates | 59s | GATES PASS | `./target/release/kxed-gates` |
| PASS | kxed-orchestrator N=10 | 17s | ORCH PASS | `KXED_N=10 ./target/release/kxed-orchestrator` |
| PASS | kxed-surfaces N=1 | 654s | SURFACES PASS | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| UNKNOWN | kxed-surfaces N=1 floors | 0s | N=1 throughput floors are calibrated on the AWS reference profile (docs/BENCH.md 3.9); this placement printed SURFACES THRESHOLDS UNKNOWN, so the PASS row covers correctness, overload recovery and budgets only | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| PASS | kxed-saturate run 1 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 2 | 252s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 3 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | image | 37s |  | `cargo xtask verify-all --only deploy` |
| PASS | compose-n1 | 7s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh n1` |
| PASS | compose-nginx | 36s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh nginx` |
| PASS | compose-caddy | 21s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh caddy` |
| PASS | compose-split | 19s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh split` |
| PASS | compose-full-stack | 43s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh full-stack` |
| PASS | container | 1s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/container-smoke.sh` |
| PASS | ec2-proxy | 20s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/ec2-proxy-smoke.sh` |

## services-up

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | tool images | 1s |  | `docker compose --profile tools build netfilter valkey-faketime postgres-faketime mysql-faketime` |
| PASS | services | 21s |  | `docker compose --profile storage --profile search --profile tidb up --detach --wait pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |
| PASS | rustfs bucket | 1s |  | `docker compose --profile storage run --rm rustfs-init` |
| PASS | tidb databases | 1s |  | `docker compose --profile tidb run --rm tidb-init` |

## rounds

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | task-sql pg | 51s |  | `cargo xtask services rounds --only task-sql --sql pg` |
| PASS | task-sql mysql | 50s |  | `cargo xtask services rounds --only task-sql --sql mysql` |
| PASS | task-sql tidb | 50s |  | `cargo xtask services rounds --only task-sql --sql tidb` |
| PASS | task-sql-pause pg | 55s |  | `cargo xtask services rounds --only task-sql-pause --sql pg` |
| PASS | task-sql-pause mysql | 55s |  | `cargo xtask services rounds --only task-sql-pause --sql mysql` |
| PASS | task-sql-clock pg | 4s |  | `cargo xtask services rounds --only task-sql-clock --sql pg` |
| FAIL | task-sql-clock mysql | 7s | cargo nextest run --profile sql --locked -p kxed-task --all-features --run-ignored all --test storage_sql -E binary(storage_sql) & test(/^server_clock::mysql::/) returned exit status: 100 | `cargo xtask services rounds --only task-sql-clock --sql mysql` |
| PASS | task-sql-blackhole pg | 10s |  | `cargo xtask services rounds --only task-sql-blackhole --sql pg` |
| PASS | task-sql-blackhole mysql | 14s |  | `cargo xtask services rounds --only task-sql-blackhole --sql mysql` |
| PASS | seaorm pg | 2s |  | `cargo xtask services rounds --only seaorm --sql pg` |
| PASS | seaorm mysql | 2s |  | `cargo xtask services rounds --only seaorm --sql mysql` |
| PASS | seaorm tidb | 3s |  | `cargo xtask services rounds --only seaorm --sql tidb` |
| PASS | auth pg | 9s |  | `cargo xtask services rounds --only auth --sql pg` |
| PASS | auth mysql | 4s |  | `cargo xtask services rounds --only auth --sql mysql` |
| PASS | auth tidb | 3s |  | `cargo xtask services rounds --only auth --sql tidb` |
| PASS | fly pg | 9s |  | `cargo xtask services rounds --only fly --sql pg` |
| PASS | fly mysql | 9s |  | `cargo xtask services rounds --only fly --sql mysql` |
| PASS | fly tidb | 5s |  | `cargo xtask services rounds --only fly --sql tidb` |
| PASS | session-sql pg | 2s |  | `cargo xtask services rounds --only session-sql --sql pg` |
| PASS | session-sql mysql | 2s |  | `cargo xtask services rounds --only session-sql --sql mysql` |
| PASS | session-sql tidb | 0s |  | `cargo xtask services rounds --only session-sql --sql tidb` |
| PASS | search-db pg | 2s |  | `cargo xtask services rounds --only search-db --sql pg` |
| PASS | search-db mysql | 40s |  | `cargo xtask services rounds --only search-db --sql mysql` |
| PASS | search-db tidb | 11s |  | `cargo xtask services rounds --only search-db --sql tidb` |
| PASS | search-sync pg | 30s |  | `cargo xtask services rounds --only search-sync --sql pg` |
| PASS | search-sync mysql | 30s |  | `cargo xtask services rounds --only search-sync --sql mysql` |
| PASS | search-sync tidb | 28s |  | `cargo xtask services rounds --only search-sync --sql tidb` |
| PASS | session pg | 3s |  | `cargo xtask services rounds --only session --sql pg` |
| PASS | redis pg | 0s |  | `cargo xtask services rounds --only redis --sql pg` |
| PASS | security-shared pg | 0s |  | `cargo xtask services rounds --only security-shared --sql pg` |
| PASS | plugin-stack pg | 6s |  | `cargo xtask services rounds --only plugin-stack --sql pg` |
| PASS | task-kv redis | 286s |  | `cargo xtask services rounds --only task-kv --kv redis` |
| PASS | task-kv valkey | 284s |  | `cargo xtask services rounds --only task-kv --kv valkey` |
| PASS | cache redis | 10s |  | `cargo xtask services rounds --only cache --kv redis` |
| PASS | cache valkey | 10s |  | `cargo xtask services rounds --only cache --kv valkey` |
| PASS | upload-s3 rustfs | 5s |  | `cargo xtask services rounds --only upload-s3 --s3 rustfs` |
| PASS | search-engines pg | 19s |  | `cargo xtask services rounds --only search-engines --sql pg` |
| PASS | redis-cluster pg | 34s |  | `cargo xtask services rounds --only redis-cluster --sql pg` |
| PASS | redis-sentinel pg | 41s |  | `cargo xtask services rounds --only redis-sentinel --sql pg` |
| PASS | services stop | 3s |  | `docker compose --profile storage --profile search --profile tidb stop pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | fuzz app_err_wire | 62s | app_err_wire execs=286050 cov=246 corp=148 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/app_err_wire.log | `cargo xtask fuzz run --seconds 60 --target app_err_wire` |
| PASS | fuzz canonical_path | 63s | canonical_path execs=283590 cov=142 corp=110 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/canonical_path.log | `cargo xtask fuzz run --seconds 60 --target canonical_path` |
| PASS | fuzz config_values | 62s | config_values execs=278950 cov=1684 corp=931 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/config_values.log | `cargo xtask fuzz run --seconds 60 --target config_values` |
| PASS | fuzz event_frame | 63s | event_frame execs=287734 cov=119 corp=49 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/event_frame.log | `cargo xtask fuzz run --seconds 60 --target event_frame` |
| PASS | fuzz fabric_frame | 62s | fabric_frame execs=1841568 cov=253 corp=86 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_frame.log | `cargo xtask fuzz run --seconds 60 --target fabric_frame` |
| PASS | fuzz fabric_gossip | 63s | fabric_gossip execs=965167 cov=266 corp=281 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip` |
| PASS | fuzz fabric_gossip_values | 63s | fabric_gossip_values execs=1362115 cov=433 corp=672 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip_values.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip_values` |
| PASS | fuzz fabric_handshake | 62s | fabric_handshake execs=1712780 cov=361 corp=9 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_handshake.log | `cargo xtask fuzz run --seconds 60 --target fabric_handshake` |
| PASS | fuzz fabric_hello | 63s | fabric_hello execs=1861341 cov=54 corp=14 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_hello.log | `cargo xtask fuzz run --seconds 60 --target fabric_hello` |
| PASS | fuzz fabric_record | 62s | fabric_record execs=1648613 cov=614 corp=249 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_record.log | `cargo xtask fuzz run --seconds 60 --target fabric_record` |
| PASS | fuzz fly_account_form | 62s | fly_account_form execs=146596 cov=1300 corp=233 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_account_form.log | `cargo xtask fuzz run --seconds 60 --target fly_account_form` |
| PASS | fuzz fly_record_key | 62s | fly_record_key execs=275330 cov=840 corp=685 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_record_key.log | `cargo xtask fuzz run --seconds 60 --target fly_record_key` |
| PASS | fuzz fly_table_cursor | 62s | fly_table_cursor execs=715783 cov=2381 corp=1079 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target fly_table_cursor` |
| PASS | fuzz forwarded_headers | 62s | forwarded_headers execs=271333 cov=318 corp=351 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/forwarded_headers.log | `cargo xtask fuzz run --seconds 60 --target forwarded_headers` |
| PASS | fuzz grpc_message_limit | 62s | grpc_message_limit execs=278963 cov=55 corp=36 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/grpc_message_limit.log | `cargo xtask fuzz run --seconds 60 --target grpc_message_limit` |
| PASS | fuzz http_headers | 62s | http_headers execs=264477 cov=1682 corp=1287 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/http_headers.log | `cargo xtask fuzz run --seconds 60 --target http_headers` |
| PASS | fuzz livecell_client_message | 62s | livecell_client_message execs=272026 cov=1701 corp=1336 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_client_message.log | `cargo xtask fuzz run --seconds 60 --target livecell_client_message` |
| PASS | fuzz livecell_forward_wire | 62s | livecell_forward_wire execs=436819 cov=3246 corp=3095 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_forward_wire.log | `cargo xtask fuzz run --seconds 60 --target livecell_forward_wire` |
| PASS | fuzz livecell_locale | 61s | livecell_locale execs=270659 cov=1408 corp=1591 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_locale.log | `cargo xtask fuzz run --seconds 60 --target livecell_locale` |
| PASS | fuzz livecell_relay_markup | 62s | livecell_relay_markup execs=445112 cov=316 corp=703 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_relay_markup.log | `cargo xtask fuzz run --seconds 60 --target livecell_relay_markup` |
| PASS | fuzz livecell_upload_headers | 62s | livecell_upload_headers execs=400306 cov=448 corp=401 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_headers.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_headers` |
| PASS | fuzz presence_client_frame | 62s | presence_client_frame execs=285902 cov=141 corp=56 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/presence_client_frame.log | `cargo xtask fuzz run --seconds 60 --target presence_client_frame` |
| PASS | fuzz resident_wire | 62s | resident_wire execs=284844 cov=300 corp=169 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/resident_wire.log | `cargo xtask fuzz run --seconds 60 --target resident_wire` |
| PASS | fuzz sdui_markdown | 62s | sdui_markdown execs=250608 cov=3775 corp=4876 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_markdown.log | `cargo xtask fuzz run --seconds 60 --target sdui_markdown` |
| PASS | fuzz sdui_query_text | 62s | sdui_query_text execs=263788 cov=1698 corp=1218 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_query_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_query_text` |
| PASS | fuzz sdui_rich_text | 62s | sdui_rich_text execs=233472 cov=4251 corp=3953 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_rich_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_rich_text` |
| PASS | fuzz sdui_table_cursor | 62s | sdui_table_cursor execs=277021 cov=1358 corp=856 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target sdui_table_cursor` |
| PASS | fuzz session_record | 61s | session_record execs=279566 cov=1870 corp=1623 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/session_record.log | `cargo xtask fuzz run --seconds 60 --target session_record` |
| PASS | fuzz task_control_wire | 61s | task_control_wire execs=844676 cov=1297 corp=962 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_control_wire.log | `cargo xtask fuzz run --seconds 60 --target task_control_wire` |
| PASS | fuzz task_remote_request | 62s | task_remote_request execs=851683 cov=794 corp=621 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_remote_request.log | `cargo xtask fuzz run --seconds 60 --target task_remote_request` |
| PASS | fuzz task_stored_record | 62s | task_stored_record execs=836930 cov=2344 corp=1128 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_stored_record.log | `cargo xtask fuzz run --seconds 60 --target task_stored_record` |
| PASS | fuzz tcp_length_prefix | 62s | tcp_length_prefix execs=285766 cov=131 corp=52 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/tcp_length_prefix.log | `cargo xtask fuzz run --seconds 60 --target tcp_length_prefix` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## perf-smoke 明细

| 结论 | 项 | 实测 | 上限 | 口径 |
| --- | --- | ---: | ---: | --- |
| PASS | B1 | 0.0367 | 0.0437 | B0 host round trip / B1 |
| PASS | B2 | 1.3917 | 1.99 | B0 host round trip / B2 |
| PASS | B3 | 0.0573 | 0.0972 | B0 host round trip / B3 |
| PASS | F1 | 0.5598 | 0.936 | B0 host round trip / F1 |
| PASS | F1d | 50.2327 | 80.3 | F1 memory Task / F1d SQLite Task |
| PASS | S2-16K | 1.5342 | 2.343 | TCP / Fabric 16384B window 32 |
| PASS | S1 | 5.3441 | 8.449 | tokio / kxed |
| PASS | S2 | 0.5566 | 1.615 | tokio / kxed |
| PASS | S3 | 0.9962 | 1.636 | axum / kxed |
| PASS | S5 | 0.9820 | 1.611 | axum / kxed |
| PASS | S7 | 1.0318 | 1.659 | tokio / kxed |
| PASS | S10 | 1.2647 | 2 | tokio / kxed |
| PASS | S15 | 2.5529 | 4.127 | tokio / kxed |
| PASS | kxed-gates run 1 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 2 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 3 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | S16 cpu_us_per_op | 59.25 | 75.00 | SURFACE_BUDGET median |
| PASS | S16 morph_bytes_per_event | 326.77 | 359.00 | SURFACE_BUDGET median |

- FAIL：kxed-surfaces did not print SURFACES PASS

## bench 明细：kxed-gates

```text
B0 host_round_trip=1.467e5/s latency=6.8us INFO-only bare-tokio-baseline
B1 4.292e6 tell/s
B2 1.070e5 ask/s
B3 2.309e6 tell/s
B4 observed=true accepted=255 latency=0.1us
B4b true
F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins=11
F1 storage=memory immediate_tasks=8192 rate=2.177e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=3.016e3/s
F2 delayed_tasks=512 admit=1.007e4/s cancel=6.030e3/s due_latency=68065.4us
F3 durable_map_reduce_partitions=512 rate=8.140e2/s max_inflight=16 per_root_max=[8, 8, 6] cancelled_completed=6
FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started=1 cancel_requests=514 local_routes=8711 remote_routes=0
FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8
CAPACITY_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9}],"launcher":"local","launcher_settings":null,"levels":[1,2,4,8,10],"start_delay_ms":750,"trials":3}
CAP N=1 trials=3 workers=1 http=30542 http_ratio=1.000 tell=2823517 tell_ratio=1.000 cpu=439348992 cpu_ratio=1.000 ask=30492 ask_ratio=1.000 min_worker_http=30230 min_worker_tell=2795475 min_worker_cpu=437988352 min_worker_ask=29306
CAP N=2 trials=3 workers=2 http=47541 http_ratio=1.557 tell=5773816 tell_ratio=2.045 cpu=867992832 cpu_ratio=1.976 ask=55691 ask_ratio=1.826 min_worker_http=23715 min_worker_tell=2818516 min_worker_cpu=432656896 min_worker_ask=27411
CAP N=4 trials=3 workers=4 http=68689 http_ratio=2.249 tell=11807146 tell_ratio=4.182 cpu=1678982400 cpu_ratio=3.822 ask=98959 ask_ratio=3.245 min_worker_http=17100 min_worker_tell=2812253 min_worker_cpu=418363136 min_worker_ask=24476
CAP N=8 trials=3 workers=8 http=78438 http_ratio=2.568 tell=19328230 tell_ratio=6.845 cpu=3346995200 cpu_ratio=7.618 ask=173732 ask_ratio=5.698 min_worker_http=9214 min_worker_tell=2352525 min_worker_cpu=408549120 min_worker_ask=21347
CAP N=10 trials=3 workers=10 http=77296 http_ratio=2.531 tell=23975369 tell_ratio=8.491 cpu=4191620352 cpu_ratio=9.541 ask=197226 ask_ratio=6.468 min_worker_http=7390 min_worker_tell=2206747 min_worker_cpu=416753920 min_worker_ask=18700
CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials=3 median
GATES PASS
```

## bench 明细：kxed-orchestrator N=10

```text
ORCH_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9},{"cpuset":null,"host":"127.0.0.1","index":10}],"late_nodes":2,"late_slots":1,"launcher":"local","launcher_settings":null,"nodes":10,"startup_allowance_ms":0,"startup_allowance_scope":"announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged"}
O1 1655ms
O1b sessions=9
O2 ok=1660898 busy=3776734 errors=0 received_delta=1660898 max_busy=62us
O3 ok=100923 busy=0 errors=0 p50=149us p99=397us
O1c 1544ms
O4s 26ms
O4 3433ms
O4u before_ok=1 holder_delta=1 after_no_route=1 routes_after=0
O5 ok=1000224 errors=0 received_delta=1000224
O4b 3491ms
O6 23ms
ORCH PASS
```

## bench 明细：kxed-surfaces N=1

```text
SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":113533.39377564967,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":134406.52540515945,"mode":"jwt","n":1,"ratio_vs_kxed":1.183850151355086,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":145401.7927982954,"mode":"plain","n":1,"ratio_vs_kxed":1.2806962600415173,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S4","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":15443.485897477382,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":15974.563958585662,"mode":"axum","n":1,"ratio_vs_kxed":1.0343884835738433,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S6","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":149470.3841950251,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":149484.37911262253,"mode":"tokio","n":1,"ratio_vs_kxed":1.0000936300369654,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S8","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":95115.28449604759,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S9","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":6819.4738606429,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":65367.73120343276,"mode":"memory","n":1,"ratio_vs_kxed":9.585450804451105,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":476269.7223260366,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S13","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":1801262.8564314533,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":2061635.0879995131,"mode":"moka","n":1,"ratio_vs_kxed":1.1445498254951487,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S17","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":15278.16148984275,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":15857.677491319106,"mode":"sea-orm","n":1,"ratio_vs_kxed":1.037931003796604,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S19","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":3082.200578480015,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S24"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"sort_server_us","median":5214.266051651143,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"page_server_us","median":5205.551764730819,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"filter_server_us","median":5193.9958249043775,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106500.0,"key":"sort_bytes","median":70672.6316680779,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106800.0,"key":"page_bytes","median":70915.90843577788,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106600.0,"key":"filter_bytes","median":70700.5638432364,"surface":"S24","verdict":"PASS"}
SURFACES THRESHOLDS UNKNOWN
SURFACES PASS
```

## bench 明细：kxed-saturate run 1

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3605008 mem_early_max=12894784 mem_late_max=12190272 mem_quarter_medians=12649000/12091968/12091968/12190272 mem_after=12190272 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1061111 rejected=161273 p50_us=108 p99_us=12289 p999_us=171299 mem_base=14156376 mem_early_max=47546992 mem_late_max=49218160 mem_quarter_medians=34210416/45810288/47907440/48628336 mem_after=44614256 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 2

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3621392 mem_early_max=12829248 mem_late_max=11403840 mem_quarter_medians=12780096/11780672/11403840/10863168 mem_after=10781248 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=985438 rejected=150380 p50_us=108 p99_us=12289 p999_us=208215 mem_base=12960344 mem_early_max=44270192 mem_late_max=45400688 mem_quarter_medians=31605360/42762864/44384880/42369648 mem_after=43025008 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 3

```text
SAT L17 accepted=563 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3605008 mem_early_max=12206632 mem_late_max=11600448 mem_quarter_medians=12141096/11436584/11452968/11502120 mem_after=11600448 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1025594 rejected=156129 p50_us=108 p99_us=12289 p999_us=171299 mem_base=13959768 mem_early_max=48464496 mem_late_max=48251504 mem_quarter_medians=34521712/45990512/47350384/47972976 mem_after=48251504 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```
