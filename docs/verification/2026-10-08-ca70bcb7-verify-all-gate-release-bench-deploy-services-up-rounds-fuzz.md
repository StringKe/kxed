# 2026-10-08 本机 ca70bcb7 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `ca70bcb7b2553e70a879a9d52b22b67f166d367b` |
| 命令 | `cargo xtask verify-all --skip reliability` |
| 总耗时 | 4370s |
| 结论 | 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 117，FAIL 0，UNKNOWN 1，SKIP 1 |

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
| `kxed-test-mysql-faketime:local` | `sha256:bc655a09b4006bd0cfa70dd4a276f9b15e294f8f18e024e6124ea56a80018e82` |
| `kxed-test-netfilter:local` | `sha256:46d2e14419b8312b9e3c165ae37b2a6fe76b04234782a4d7eb28f26524abc80a` |
| `kxed-test-postgres-faketime:local` | `sha256:1cba7b57fb153de1283c582412523e5450c0576eb8a2b07d3787fac4dce44859` |
| `kxed-test-valkey-faketime:local` | `sha256:b030f292f22c9a247cf78cac31c3d4476a9f885bb0b951e2579ee13d9f0339e9` |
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
| PASS | advisory | 4s |  | `cargo xtask gate --only advisory` |
| PASS | fuzz-check | 0s |  | `cargo xtask gate --only fuzz-check` |
| PASS | clippy | 1s |  | `cargo xtask gate --only clippy` |
| PASS | test-build | 1s |  | `cargo xtask gate --only test-build` |
| PASS | test | 73s |  | `cargo xtask gate --only test` |
| PASS | doctest | 9s |  | `cargo xtask gate --only doctest` |
| PASS | examples-and-guides | 61s |  | `cargo xtask gate --only examples-and-guides` |
| PASS | browser-check | 1s |  | `cargo xtask gate --only browser-check` |
| PASS | browser-test | 6s |  | `cargo xtask gate --only browser-test` |
| PASS | browser-bundle | 0s |  | `cargo xtask gate --only browser-bundle` |
| PASS | browser-assets-clean | 0s |  | `cargo xtask gate --only browser-assets-clean` |
| PASS | smoke-build | 1s |  | `cargo xtask gate --only smoke-build` |
| PASS | cluster-smokes | 26s |  | `cargo xtask gate --only cluster-smokes` |
| PASS | browser-regression | 27s |  | `cargo xtask gate --only browser-regression` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | package | 165s |  | `cargo xtask release --only package` |
| PASS | license | 1s |  | `cargo xtask release --only license` |
| PASS | rustdoc | 59s |  | `cargo xtask release --only rustdoc` |
| PASS | compose | 2s |  | `cargo xtask release --only compose` |
| PASS | deploy-static | 15s |  | `cargo xtask release --only deploy-static` |
| PASS | perf-smoke | 568s |  | `cargo xtask release --only perf-smoke` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | build | 21s |  | `cargo build --locked --release -p kxed-bench --bins` |
| PASS | kxed-gates | 58s | GATES PASS | `./target/release/kxed-gates` |
| PASS | kxed-orchestrator N=10 | 17s | ORCH PASS | `KXED_N=10 ./target/release/kxed-orchestrator` |
| PASS | kxed-surfaces N=1 | 653s | SURFACES PASS | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| UNKNOWN | kxed-surfaces N=1 floors | 0s | N=1 throughput floors are calibrated on the AWS reference profile (docs/BENCH.md 3.9); this placement printed SURFACES THRESHOLDS UNKNOWN, so the PASS row covers correctness, overload recovery and budgets only | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| PASS | kxed-saturate run 1 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 2 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 3 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | image | 52s |  | `cargo xtask verify-all --only deploy` |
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
| PASS | services | 22s |  | `docker compose --profile storage --profile search --profile tidb up --detach --wait pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |
| PASS | rustfs bucket | 1s |  | `docker compose --profile storage run --rm rustfs-init` |
| PASS | tidb databases | 1s |  | `docker compose --profile tidb run --rm tidb-init` |

## rounds

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | task-sql pg | 67s |  | `cargo xtask services rounds --only task-sql --sql pg` |
| PASS | task-sql mysql | 50s |  | `cargo xtask services rounds --only task-sql --sql mysql` |
| PASS | task-sql tidb | 51s |  | `cargo xtask services rounds --only task-sql --sql tidb` |
| PASS | task-sql-pause pg | 54s |  | `cargo xtask services rounds --only task-sql-pause --sql pg` |
| PASS | task-sql-pause mysql | 56s |  | `cargo xtask services rounds --only task-sql-pause --sql mysql` |
| PASS | task-sql-clock pg | 5s |  | `cargo xtask services rounds --only task-sql-clock --sql pg` |
| PASS | task-sql-clock mysql | 9s |  | `cargo xtask services rounds --only task-sql-clock --sql mysql` |
| PASS | task-sql-blackhole pg | 10s |  | `cargo xtask services rounds --only task-sql-blackhole --sql pg` |
| PASS | task-sql-blackhole mysql | 13s |  | `cargo xtask services rounds --only task-sql-blackhole --sql mysql` |
| PASS | seaorm pg | 5s |  | `cargo xtask services rounds --only seaorm --sql pg` |
| PASS | seaorm mysql | 4s |  | `cargo xtask services rounds --only seaorm --sql mysql` |
| PASS | seaorm tidb | 3s |  | `cargo xtask services rounds --only seaorm --sql tidb` |
| PASS | auth pg | 9s |  | `cargo xtask services rounds --only auth --sql pg` |
| PASS | auth mysql | 3s |  | `cargo xtask services rounds --only auth --sql mysql` |
| PASS | auth tidb | 3s |  | `cargo xtask services rounds --only auth --sql tidb` |
| PASS | fly pg | 17s |  | `cargo xtask services rounds --only fly --sql pg` |
| PASS | fly mysql | 7s |  | `cargo xtask services rounds --only fly --sql mysql` |
| PASS | fly tidb | 5s |  | `cargo xtask services rounds --only fly --sql tidb` |
| PASS | session-sql pg | 3s |  | `cargo xtask services rounds --only session-sql --sql pg` |
| PASS | session-sql mysql | 3s |  | `cargo xtask services rounds --only session-sql --sql mysql` |
| PASS | session-sql tidb | 0s |  | `cargo xtask services rounds --only session-sql --sql tidb` |
| PASS | search-db pg | 7s |  | `cargo xtask services rounds --only search-db --sql pg` |
| PASS | search-db mysql | 22s |  | `cargo xtask services rounds --only search-db --sql mysql` |
| PASS | search-db tidb | 37s |  | `cargo xtask services rounds --only search-db --sql tidb` |
| PASS | search-sync pg | 30s |  | `cargo xtask services rounds --only search-sync --sql pg` |
| PASS | search-sync mysql | 29s |  | `cargo xtask services rounds --only search-sync --sql mysql` |
| PASS | search-sync tidb | 27s |  | `cargo xtask services rounds --only search-sync --sql tidb` |
| PASS | session pg | 5s |  | `cargo xtask services rounds --only session --sql pg` |
| PASS | redis pg | 3s |  | `cargo xtask services rounds --only redis --sql pg` |
| PASS | security-shared pg | 3s |  | `cargo xtask services rounds --only security-shared --sql pg` |
| PASS | plugin-stack pg | 17s |  | `cargo xtask services rounds --only plugin-stack --sql pg` |
| PASS | task-kv redis | 292s |  | `cargo xtask services rounds --only task-kv --kv redis` |
| PASS | task-kv valkey | 286s |  | `cargo xtask services rounds --only task-kv --kv valkey` |
| PASS | cache redis | 14s |  | `cargo xtask services rounds --only cache --kv redis` |
| PASS | cache valkey | 10s |  | `cargo xtask services rounds --only cache --kv valkey` |
| PASS | upload-s3 rustfs | 10s |  | `cargo xtask services rounds --only upload-s3 --s3 rustfs` |
| PASS | search-engines pg | 29s |  | `cargo xtask services rounds --only search-engines --sql pg` |
| PASS | redis-cluster pg | 35s |  | `cargo xtask services rounds --only redis-cluster --sql pg` |
| PASS | redis-sentinel pg | 41s |  | `cargo xtask services rounds --only redis-sentinel --sql pg` |
| PASS | services stop | 3s |  | `docker compose --profile storage --profile search --profile tidb stop pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | fuzz app_err_wire | 63s | app_err_wire execs=285649 cov=246 corp=148 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/app_err_wire.log | `cargo xtask fuzz run --seconds 60 --target app_err_wire` |
| PASS | fuzz canonical_path | 62s | canonical_path execs=283424 cov=142 corp=110 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/canonical_path.log | `cargo xtask fuzz run --seconds 60 --target canonical_path` |
| PASS | fuzz config_values | 63s | config_values execs=279799 cov=1680 corp=900 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/config_values.log | `cargo xtask fuzz run --seconds 60 --target config_values` |
| PASS | fuzz event_frame | 63s | event_frame execs=287492 cov=119 corp=49 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/event_frame.log | `cargo xtask fuzz run --seconds 60 --target event_frame` |
| PASS | fuzz fabric_frame | 62s | fabric_frame execs=1842657 cov=253 corp=88 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_frame.log | `cargo xtask fuzz run --seconds 60 --target fabric_frame` |
| PASS | fuzz fabric_gossip | 63s | fabric_gossip execs=1008027 cov=266 corp=266 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip` |
| PASS | fuzz fabric_gossip_values | 62s | fabric_gossip_values execs=1448533 cov=432 corp=655 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip_values.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip_values` |
| PASS | fuzz fabric_handshake | 63s | fabric_handshake execs=1709795 cov=361 corp=9 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_handshake.log | `cargo xtask fuzz run --seconds 60 --target fabric_handshake` |
| PASS | fuzz fabric_hello | 62s | fabric_hello execs=1860126 cov=54 corp=14 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_hello.log | `cargo xtask fuzz run --seconds 60 --target fabric_hello` |
| PASS | fuzz fabric_record | 62s | fabric_record execs=1714086 cov=614 corp=238 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_record.log | `cargo xtask fuzz run --seconds 60 --target fabric_record` |
| PASS | fuzz fly_account_form | 62s | fly_account_form execs=151631 cov=1300 corp=229 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_account_form.log | `cargo xtask fuzz run --seconds 60 --target fly_account_form` |
| PASS | fuzz fly_record_key | 62s | fly_record_key execs=282684 cov=835 corp=669 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_record_key.log | `cargo xtask fuzz run --seconds 60 --target fly_record_key` |
| PASS | fuzz fly_table_cursor | 62s | fly_table_cursor execs=738090 cov=2373 corp=1054 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target fly_table_cursor` |
| PASS | fuzz forwarded_headers | 62s | forwarded_headers execs=279439 cov=317 corp=341 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/forwarded_headers.log | `cargo xtask fuzz run --seconds 60 --target forwarded_headers` |
| PASS | fuzz grpc_message_limit | 62s | grpc_message_limit execs=286406 cov=55 corp=36 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/grpc_message_limit.log | `cargo xtask fuzz run --seconds 60 --target grpc_message_limit` |
| PASS | fuzz http_headers | 62s | http_headers execs=273317 cov=1617 corp=1248 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/http_headers.log | `cargo xtask fuzz run --seconds 60 --target http_headers` |
| PASS | fuzz livecell_client_message | 62s | livecell_client_message execs=280034 cov=1730 corp=1272 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_client_message.log | `cargo xtask fuzz run --seconds 60 --target livecell_client_message` |
| PASS | fuzz livecell_forward_wire | 62s | livecell_forward_wire execs=451902 cov=3108 corp=2865 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_forward_wire.log | `cargo xtask fuzz run --seconds 60 --target livecell_forward_wire` |
| PASS | fuzz livecell_locale | 62s | livecell_locale execs=263435 cov=1403 corp=1550 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_locale.log | `cargo xtask fuzz run --seconds 60 --target livecell_locale` |
| PASS | fuzz livecell_relay_markup | 62s | livecell_relay_markup execs=434329 cov=316 corp=691 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_relay_markup.log | `cargo xtask fuzz run --seconds 60 --target livecell_relay_markup` |
| PASS | fuzz livecell_upload_headers | 62s | livecell_upload_headers execs=391408 cov=448 corp=401 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_headers.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_headers` |
| PASS | fuzz presence_client_frame | 62s | presence_client_frame execs=277969 cov=141 corp=56 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/presence_client_frame.log | `cargo xtask fuzz run --seconds 60 --target presence_client_frame` |
| PASS | fuzz resident_wire | 62s | resident_wire execs=277433 cov=299 corp=166 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/resident_wire.log | `cargo xtask fuzz run --seconds 60 --target resident_wire` |
| PASS | fuzz sdui_markdown | 62s | sdui_markdown execs=244609 cov=3744 corp=4537 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_markdown.log | `cargo xtask fuzz run --seconds 60 --target sdui_markdown` |
| PASS | fuzz sdui_query_text | 62s | sdui_query_text execs=257799 cov=1547 corp=1051 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_query_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_query_text` |
| PASS | fuzz sdui_rich_text | 62s | sdui_rich_text execs=229051 cov=4180 corp=3622 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_rich_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_rich_text` |
| PASS | fuzz sdui_table_cursor | 62s | sdui_table_cursor execs=269656 cov=1355 corp=841 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target sdui_table_cursor` |
| PASS | fuzz session_record | 62s | session_record execs=276268 cov=1850 corp=1541 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/session_record.log | `cargo xtask fuzz run --seconds 60 --target session_record` |
| PASS | fuzz task_control_wire | 62s | task_control_wire execs=837281 cov=1297 corp=957 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_control_wire.log | `cargo xtask fuzz run --seconds 60 --target task_control_wire` |
| PASS | fuzz task_remote_request | 62s | task_remote_request execs=845180 cov=794 corp=620 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_remote_request.log | `cargo xtask fuzz run --seconds 60 --target task_remote_request` |
| PASS | fuzz task_stored_record | 62s | task_stored_record execs=828466 cov=2338 corp=1118 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_stored_record.log | `cargo xtask fuzz run --seconds 60 --target task_stored_record` |
| PASS | fuzz tcp_length_prefix | 62s | tcp_length_prefix execs=282549 cov=131 corp=52 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/tcp_length_prefix.log | `cargo xtask fuzz run --seconds 60 --target tcp_length_prefix` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## perf-smoke 明细

| 结论 | 项 | 实测 | 上限 | 口径 |
| --- | --- | ---: | ---: | --- |
| PASS | B1 | 0.0299 | 0.0437 | B0 host round trip / B1 |
| PASS | B2 | 1.4140 | 1.99 | B0 host round trip / B2 |
| PASS | B3 | 0.0574 | 0.0972 | B0 host round trip / B3 |
| PASS | F1 | 0.5808 | 0.936 | B0 host round trip / F1 |
| PASS | F1d | 48.3215 | 80.3 | F1 memory Task / F1d SQLite Task |
| PASS | S2-16K | 1.5245 | 2.343 | TCP / Fabric 16384B window 32 |
| PASS | S1 | 5.4016 | 8.449 | tokio / kxed |
| PASS | S2 | 0.6499 | 1.615 | tokio / kxed |
| PASS | S3 | 1.1447 | 1.636 | axum / kxed |
| PASS | S5 | 1.0226 | 1.611 | axum / kxed |
| PASS | S7 | 1.1514 | 1.659 | tokio / kxed |
| PASS | S10 | 1.2742 | 2 | tokio / kxed |
| PASS | S15 | 2.5429 | 4.127 | tokio / kxed |
| PASS | kxed-gates run 1 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 2 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 3 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | S16 cpu_us_per_op | 60.05 | 75.00 | SURFACE_BUDGET median |
| PASS | S16 morph_bytes_per_event | 326.83 | 359.00 | SURFACE_BUDGET median |

## bench 明细：kxed-gates

```text
B0 host_round_trip=1.484e5/s latency=6.7us INFO-only bare-tokio-baseline
B1 4.298e6 tell/s
B2 1.064e5 ask/s
B3 2.570e6 tell/s
B4 observed=true accepted=255 latency=0.1us
B4b true
F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins=11
F1 storage=memory immediate_tasks=8192 rate=2.351e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=5.233e3/s
F2 delayed_tasks=512 admit=1.003e4/s cancel=6.268e3/s due_latency=72949.8us
F3 durable_map_reduce_partitions=512 rate=7.830e2/s max_inflight=16 per_root_max=[8, 8, 5] cancelled_completed=5
FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started=1 cancel_requests=514 local_routes=8710 remote_routes=0
FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8
CAPACITY_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9}],"launcher":"local","launcher_settings":null,"levels":[1,2,4,8,10],"start_delay_ms":750,"trials":3}
CAP N=1 trials=3 workers=1 http=29921 http_ratio=1.000 tell=2863616 tell_ratio=1.000 cpu=441125376 cpu_ratio=1.000 ask=30857 ask_ratio=1.000 min_worker_http=29425 min_worker_tell=2766679 min_worker_cpu=438706944 min_worker_ask=29703
CAP N=2 trials=3 workers=2 http=46964 http_ratio=1.570 tell=5680764 tell_ratio=1.984 cpu=827493120 cpu_ratio=1.876 ask=54680 ask_ratio=1.772 min_worker_http=23020 min_worker_tell=2808802 min_worker_cpu=402544896 min_worker_ask=24393
CAP N=4 trials=3 workers=4 http=67983 http_ratio=2.272 tell=11855505 tell_ratio=4.140 cpu=1685971712 cpu_ratio=3.822 ask=99876 ask_ratio=3.237 min_worker_http=16933 min_worker_tell=2857128 min_worker_cpu=419696640 min_worker_ask=23350
CAP N=8 trials=3 workers=8 http=78240 http_ratio=2.615 tell=18983073 tell_ratio=6.629 cpu=3352346880 cpu_ratio=7.600 ask=175185 ask_ratio=5.677 min_worker_http=9683 min_worker_tell=2117574 min_worker_cpu=417816320 min_worker_ask=21715
CAP N=10 trials=3 workers=10 http=77409 http_ratio=2.587 tell=23537784 tell_ratio=8.220 cpu=4191043840 cpu_ratio=9.501 ask=195130 ask_ratio=6.324 min_worker_http=7197 min_worker_tell=2123316 min_worker_cpu=417550080 min_worker_ask=19015
CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials=3 median
GATES PASS
```

## bench 明细：kxed-orchestrator N=10

```text
ORCH_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9},{"cpuset":null,"host":"127.0.0.1","index":10}],"late_nodes":2,"late_slots":1,"launcher":"local","launcher_settings":null,"nodes":10,"startup_allowance_ms":0,"startup_allowance_scope":"announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged"}
O1 1749ms
O1b sessions=9
O2 ok=1626969 busy=3742894 errors=0 received_delta=1626969 max_busy=68us
O3 ok=102494 busy=0 errors=0 p50=149us p99=299us
O1c 1648ms
O4s 12ms
O4 3247ms
O4u before_ok=1 holder_delta=1 after_no_route=1 routes_after=0
O5 ok=978680 errors=0 received_delta=978680
O4b 3484ms
O6 24ms
ORCH PASS
```

## bench 明细：kxed-surfaces N=1

```text
SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":119996.32010818351,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":131023.64535320038,"mode":"jwt","n":1,"ratio_vs_kxed":1.0918971951396101,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":137688.23913891488,"mode":"plain","n":1,"ratio_vs_kxed":1.1474371798633582,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S4","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":14040.445898144648,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":15618.774972745545,"mode":"axum","n":1,"ratio_vs_kxed":1.1124130306153213,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S6","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":149585.31746709102,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":140706.0622805709,"mode":"tokio","n":1,"ratio_vs_kxed":0.9406408641110545,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S8","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":96787.30962885711,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S9","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":6748.483196694124,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":65411.28112791442,"mode":"memory","n":1,"ratio_vs_kxed":9.692738237824674,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":476792.72943803476,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S13","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":1800001.6496726428,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":2079921.1099949724,"mode":"moka","n":1,"ratio_vs_kxed":1.1555106687670187,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S17","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":15477.110501153553,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":16095.15845355054,"mode":"sea-orm","n":1,"ratio_vs_kxed":1.039933032225293,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S19","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":3115.5698861217707,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S24"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"sort_server_us","median":5204.5452919123845,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"page_server_us","median":5167.825156540084,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"filter_server_us","median":5157.27359162082,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106500.0,"key":"sort_bytes","median":70673.12647554807,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106800.0,"key":"page_bytes","median":70915.98562975485,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106600.0,"key":"filter_bytes","median":70700.32754972493,"surface":"S24","verdict":"PASS"}
SURFACES THRESHOLDS UNKNOWN
SURFACES PASS
```

## bench 明细：kxed-saturate run 1

```text
SAT L17 accepted=560 rejected=787 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3588624 mem_early_max=12829224 mem_late_max=11600448 mem_quarter_medians=12763688/11338280/11567680/11551296 mem_after=11190848 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1071896 rejected=162911 p50_us=108 p99_us=12289 p999_us=171299 mem_base=13271640 mem_early_max=48005744 mem_late_max=44909192 mem_quarter_medians=34177648/45875824/44384904/42533512 mem_after=41452168 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 2

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3637776 mem_early_max=12943912 mem_late_max=11731520 mem_quarter_medians=12911144/12059176/11731520/10830400 mem_after=10846784 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1073189 rejected=163023 p50_us=108 p99_us=12289 p999_us=171299 mem_base=13156952 mem_early_max=40960624 mem_late_max=42844784 mem_quarter_medians=30622320/38257264/41648752/42271344 mem_after=42320496 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 3

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3637776 mem_early_max=12829248 mem_late_max=12747328 mem_quarter_medians=12714560/12730944/12730944/11960896 mem_after=11665984 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=984523 rejected=150450 p50_us=108 p99_us=12903 p999_us=179864 mem_base=13976152 mem_early_max=43991664 mem_late_max=45204080 mem_quarter_medians=30327408/43303536/44270192/44483184 mem_after=45007472 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```
