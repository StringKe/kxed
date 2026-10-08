# 2026-10-08 本机 d12a3841 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `d12a3841215356ff63834c6467bed10360c54589` |
| 命令 | `cargo xtask verify-all --skip reliability` |
| 总耗时 | 4738s |
| 结论 | 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 118，FAIL 0，UNKNOWN 1，SKIP 1 |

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
| `kxed-test-mysql-faketime:local` | `sha256:e809a0adecd8809f75ba2b7f3e133387ece86f196614fa4d503f54b8daea65b2` |
| `kxed-test-netfilter:local` | `sha256:e4750adec78461e0dec566953e31c1e57564ed808cfc7383d76cc58724f54722` |
| `kxed-test-postgres-faketime:local` | `sha256:086128537df383d5e449d537b7787fa2f7b602f409de51d352e380567fb05dcb` |
| `kxed-test-valkey-faketime:local` | `sha256:5ba4707fddb6d62e7f3b64f843b1e326e083c77ad9d474c2f6930058da66385e` |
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
| PASS | fmt | 3s |  | `cargo xtask gate --only fmt` |
| PASS | xtask-test | 3s |  | `cargo xtask gate --only xtask-test` |
| PASS | code-shape | 0s |  | `cargo xtask gate --only code-shape` |
| PASS | manifest-check | 0s |  | `cargo xtask gate --only manifest-check` |
| PASS | docs-check | 10s |  | `cargo xtask gate --only docs-check` |
| PASS | advisory | 9s |  | `cargo xtask gate --only advisory` |
| PASS | fuzz-check | 0s |  | `cargo xtask gate --only fuzz-check` |
| PASS | clippy | 1s |  | `cargo xtask gate --only clippy` |
| PASS | test-build | 2s |  | `cargo xtask gate --only test-build` |
| PASS | test | 81s |  | `cargo xtask gate --only test` |
| PASS | doctest | 14s |  | `cargo xtask gate --only doctest` |
| PASS | examples-and-guides | 63s |  | `cargo xtask gate --only examples-and-guides` |
| PASS | browser-check | 1s |  | `cargo xtask gate --only browser-check` |
| PASS | browser-test | 6s |  | `cargo xtask gate --only browser-test` |
| PASS | browser-bundle | 0s |  | `cargo xtask gate --only browser-bundle` |
| PASS | browser-assets-clean | 0s |  | `cargo xtask gate --only browser-assets-clean` |
| PASS | smoke-build | 1s |  | `cargo xtask gate --only smoke-build` |
| PASS | cluster-smokes | 26s |  | `cargo xtask gate --only cluster-smokes` |
| PASS | browser-regression | 28s |  | `cargo xtask gate --only browser-regression` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | package | 160s |  | `cargo xtask release --only package` |
| PASS | license | 1s |  | `cargo xtask release --only license` |
| PASS | rustdoc | 83s |  | `cargo xtask release --only rustdoc` |
| PASS | compose | 2s |  | `cargo xtask release --only compose` |
| PASS | deploy-static | 18s |  | `cargo xtask release --only deploy-static` |
| PASS | perf-smoke | 772s |  | `cargo xtask release --only perf-smoke` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | build | 29s |  | `cargo build --locked --release -p kxed-bench --bins` |
| PASS | kxed-gates | 58s | GATES PASS | `./target/release/kxed-gates` |
| PASS | kxed-orchestrator N=10 | 18s | ORCH PASS | `KXED_N=10 ./target/release/kxed-orchestrator` |
| PASS | kxed-surfaces N=1 | 653s | SURFACES PASS | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| UNKNOWN | kxed-surfaces N=1 floors | 0s | N=1 throughput floors are calibrated on the AWS reference profile (docs/BENCH.md 3.9); this placement printed SURFACES THRESHOLDS UNKNOWN, so the PASS row covers correctness, overload recovery and budgets only | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| PASS | kxed-saturate run 1 | 251s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 2 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| PASS | kxed-saturate run 3 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | image | 79s |  | `cargo xtask verify-all --only deploy` |
| PASS | compose-n1 | 8s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh n1` |
| PASS | compose-nginx | 37s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh nginx` |
| PASS | compose-caddy | 21s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh caddy` |
| PASS | compose-split | 20s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh split` |
| PASS | compose-full-stack | 46s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh full-stack` |
| PASS | container | 1s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/container-smoke.sh` |
| PASS | ec2-proxy | 23s |  | `KXED_IMAGE=kxed-full-backend:local tests/deploy/ec2-proxy-smoke.sh` |

## services-up

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | tool images | 1s |  | `docker compose --profile tools build netfilter valkey-faketime postgres-faketime mysql-faketime` |
| PASS | services | 22s |  | `docker compose --profile storage --profile search --profile tidb up --detach --wait pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |
| PASS | rustfs bucket | 2s |  | `docker compose --profile storage run --rm rustfs-init` |
| PASS | tidb databases | 2s |  | `docker compose --profile tidb run --rm tidb-init` |

## rounds

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | task-sql pg | 96s |  | `cargo xtask services rounds --only task-sql --sql pg` |
| PASS | task-sql mysql | 53s |  | `cargo xtask services rounds --only task-sql --sql mysql` |
| PASS | task-sql tidb | 58s |  | `cargo xtask services rounds --only task-sql --sql tidb` |
| PASS | task-sql-pause pg | 55s |  | `cargo xtask services rounds --only task-sql-pause --sql pg` |
| PASS | task-sql-pause mysql | 56s |  | `cargo xtask services rounds --only task-sql-pause --sql mysql` |
| PASS | task-sql-clock pg | 5s |  | `cargo xtask services rounds --only task-sql-clock --sql pg` |
| PASS | task-sql-clock mysql | 10s |  | `cargo xtask services rounds --only task-sql-clock --sql mysql` |
| PASS | task-sql-blackhole pg | 11s |  | `cargo xtask services rounds --only task-sql-blackhole --sql pg` |
| PASS | task-sql-blackhole mysql | 15s |  | `cargo xtask services rounds --only task-sql-blackhole --sql mysql` |
| PASS | seaorm pg | 4s |  | `cargo xtask services rounds --only seaorm --sql pg` |
| PASS | seaorm mysql | 3s |  | `cargo xtask services rounds --only seaorm --sql mysql` |
| PASS | seaorm tidb | 3s |  | `cargo xtask services rounds --only seaorm --sql tidb` |
| PASS | auth pg | 15s |  | `cargo xtask services rounds --only auth --sql pg` |
| PASS | auth mysql | 3s |  | `cargo xtask services rounds --only auth --sql mysql` |
| PASS | auth tidb | 3s |  | `cargo xtask services rounds --only auth --sql tidb` |
| PASS | fly pg | 18s |  | `cargo xtask services rounds --only fly --sql pg` |
| PASS | fly mysql | 7s |  | `cargo xtask services rounds --only fly --sql mysql` |
| PASS | fly tidb | 5s |  | `cargo xtask services rounds --only fly --sql tidb` |
| PASS | session-sql pg | 2s |  | `cargo xtask services rounds --only session-sql --sql pg` |
| PASS | session-sql mysql | 2s |  | `cargo xtask services rounds --only session-sql --sql mysql` |
| PASS | session-sql tidb | 0s |  | `cargo xtask services rounds --only session-sql --sql tidb` |
| PASS | search-db pg | 5s |  | `cargo xtask services rounds --only search-db --sql pg` |
| PASS | search-db mysql | 45s |  | `cargo xtask services rounds --only search-db --sql mysql` |
| PASS | search-db tidb | 36s |  | `cargo xtask services rounds --only search-db --sql tidb` |
| PASS | search-sync pg | 30s |  | `cargo xtask services rounds --only search-sync --sql pg` |
| PASS | search-sync mysql | 30s |  | `cargo xtask services rounds --only search-sync --sql mysql` |
| PASS | search-sync tidb | 27s |  | `cargo xtask services rounds --only search-sync --sql tidb` |
| PASS | session pg | 3s |  | `cargo xtask services rounds --only session --sql pg` |
| PASS | redis pg | 2s |  | `cargo xtask services rounds --only redis --sql pg` |
| PASS | security-shared pg | 2s |  | `cargo xtask services rounds --only security-shared --sql pg` |
| PASS | plugin-stack pg | 22s |  | `cargo xtask services rounds --only plugin-stack --sql pg` |
| PASS | task-kv redis | 291s |  | `cargo xtask services rounds --only task-kv --kv redis` |
| PASS | task-kv valkey | 285s |  | `cargo xtask services rounds --only task-kv --kv valkey` |
| PASS | cache redis | 12s |  | `cargo xtask services rounds --only cache --kv redis` |
| PASS | cache valkey | 10s |  | `cargo xtask services rounds --only cache --kv valkey` |
| PASS | upload-s3 rustfs | 9s |  | `cargo xtask services rounds --only upload-s3 --s3 rustfs` |
| PASS | search-engines pg | 26s |  | `cargo xtask services rounds --only search-engines --sql pg` |
| PASS | redis-cluster pg | 36s |  | `cargo xtask services rounds --only redis-cluster --sql pg` |
| PASS | redis-sentinel pg | 37s |  | `cargo xtask services rounds --only redis-sentinel --sql pg` |
| PASS | services stop | 3s |  | `docker compose --profile storage --profile search --profile tidb stop pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | fuzz app_err_wire | 63s | app_err_wire execs=279842 cov=246 corp=149 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/app_err_wire.log | `cargo xtask fuzz run --seconds 60 --target app_err_wire` |
| PASS | fuzz canonical_path | 63s | canonical_path execs=277462 cov=142 corp=109 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/canonical_path.log | `cargo xtask fuzz run --seconds 60 --target canonical_path` |
| PASS | fuzz config_values | 63s | config_values execs=271975 cov=1685 corp=944 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/config_values.log | `cargo xtask fuzz run --seconds 60 --target config_values` |
| PASS | fuzz event_frame | 63s | event_frame execs=281439 cov=119 corp=50 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/event_frame.log | `cargo xtask fuzz run --seconds 60 --target event_frame` |
| PASS | fuzz fabric_frame | 63s | fabric_frame execs=1812631 cov=253 corp=89 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_frame.log | `cargo xtask fuzz run --seconds 60 --target fabric_frame` |
| PASS | fuzz fabric_gossip | 63s | fabric_gossip execs=960546 cov=266 corp=280 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip` |
| PASS | fuzz fabric_gossip_values | 63s | fabric_gossip_values execs=1311061 cov=434 corp=675 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip_values.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip_values` |
| PASS | fuzz fabric_handshake | 63s | fabric_handshake execs=1678635 cov=361 corp=9 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_handshake.log | `cargo xtask fuzz run --seconds 60 --target fabric_handshake` |
| PASS | fuzz fabric_hello | 62s | fabric_hello execs=1827101 cov=54 corp=14 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_hello.log | `cargo xtask fuzz run --seconds 60 --target fabric_hello` |
| PASS | fuzz fabric_record | 62s | fabric_record execs=1708220 cov=614 corp=256 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_record.log | `cargo xtask fuzz run --seconds 60 --target fabric_record` |
| PASS | fuzz fly_account_form | 62s | fly_account_form execs=151802 cov=1300 corp=230 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_account_form.log | `cargo xtask fuzz run --seconds 60 --target fly_account_form` |
| PASS | fuzz fly_record_key | 62s | fly_record_key execs=281394 cov=854 corp=700 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_record_key.log | `cargo xtask fuzz run --seconds 60 --target fly_record_key` |
| PASS | fuzz fly_table_cursor | 62s | fly_table_cursor execs=732068 cov=2386 corp=1119 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target fly_table_cursor` |
| PASS | fuzz forwarded_headers | 62s | forwarded_headers execs=277753 cov=318 corp=356 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/forwarded_headers.log | `cargo xtask fuzz run --seconds 60 --target forwarded_headers` |
| PASS | fuzz grpc_message_limit | 62s | grpc_message_limit execs=285487 cov=55 corp=36 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/grpc_message_limit.log | `cargo xtask fuzz run --seconds 60 --target grpc_message_limit` |
| PASS | fuzz http_headers | 62s | http_headers execs=269704 cov=1933 corp=1417 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/http_headers.log | `cargo xtask fuzz run --seconds 60 --target http_headers` |
| PASS | fuzz livecell_client_message | 62s | livecell_client_message execs=277246 cov=1729 corp=1408 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_client_message.log | `cargo xtask fuzz run --seconds 60 --target livecell_client_message` |
| PASS | fuzz livecell_forward_wire | 62s | livecell_forward_wire execs=444210 cov=3330 corp=3328 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_forward_wire.log | `cargo xtask fuzz run --seconds 60 --target livecell_forward_wire` |
| PASS | fuzz livecell_locale | 61s | livecell_locale execs=268816 cov=1410 corp=1625 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_locale.log | `cargo xtask fuzz run --seconds 60 --target livecell_locale` |
| PASS | fuzz livecell_relay_markup | 62s | livecell_relay_markup execs=442237 cov=321 corp=732 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_relay_markup.log | `cargo xtask fuzz run --seconds 60 --target livecell_relay_markup` |
| PASS | fuzz livecell_upload_headers | 62s | livecell_upload_headers execs=398920 cov=448 corp=406 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_headers.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_headers` |
| PASS | fuzz livecell_upload_token | 62s | livecell_upload_token execs=280957 cov=104 corp=53 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_token.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_token` |
| PASS | fuzz presence_client_frame | 62s | presence_client_frame execs=284503 cov=141 corp=56 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/presence_client_frame.log | `cargo xtask fuzz run --seconds 60 --target presence_client_frame` |
| PASS | fuzz resident_wire | 62s | resident_wire execs=284214 cov=300 corp=168 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/resident_wire.log | `cargo xtask fuzz run --seconds 60 --target resident_wire` |
| PASS | fuzz sdui_markdown | 62s | sdui_markdown execs=246003 cov=3822 corp=5176 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_markdown.log | `cargo xtask fuzz run --seconds 60 --target sdui_markdown` |
| PASS | fuzz sdui_query_text | 62s | sdui_query_text execs=261504 cov=1823 corp=1379 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_query_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_query_text` |
| PASS | fuzz sdui_rich_text | 62s | sdui_rich_text execs=228035 cov=4297 corp=4301 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_rich_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_rich_text` |
| PASS | fuzz sdui_table_cursor | 61s | sdui_table_cursor execs=280310 cov=1364 corp=876 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target sdui_table_cursor` |
| PASS | fuzz session_record | 61s | session_record execs=274920 cov=1884 corp=1680 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/session_record.log | `cargo xtask fuzz run --seconds 60 --target session_record` |
| PASS | fuzz task_control_wire | 62s | task_control_wire execs=839585 cov=1298 corp=977 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_control_wire.log | `cargo xtask fuzz run --seconds 60 --target task_control_wire` |
| PASS | fuzz task_remote_request | 62s | task_remote_request execs=843905 cov=794 corp=627 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_remote_request.log | `cargo xtask fuzz run --seconds 60 --target task_remote_request` |
| PASS | fuzz task_stored_record | 62s | task_stored_record execs=830807 cov=2351 corp=1147 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_stored_record.log | `cargo xtask fuzz run --seconds 60 --target task_stored_record` |
| PASS | fuzz tcp_length_prefix | 62s | tcp_length_prefix execs=282158 cov=131 corp=52 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/tcp_length_prefix.log | `cargo xtask fuzz run --seconds 60 --target tcp_length_prefix` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## perf-smoke 明细

| 结论 | 项 | 实测 | 上限 | 口径 |
| --- | --- | ---: | ---: | --- |
| PASS | B1 | 0.0295 | 0.0437 | B0 host round trip / B1 |
| PASS | B2 | 1.3763 | 1.99 | B0 host round trip / B2 |
| PASS | B3 | 0.0644 | 0.0972 | B0 host round trip / B3 |
| PASS | F1 | 0.5474 | 0.936 | B0 host round trip / F1 |
| PASS | F1d | 58.3714 | 80.3 | F1 memory Task / F1d SQLite Task |
| PASS | S2-16K | 1.5220 | 2.343 | TCP / Fabric 16384B window 32 |
| PASS | S1 | 5.3692 | 8.449 | tokio / kxed |
| PASS | S2 | 0.6305 | 1.615 | tokio / kxed |
| PASS | S3 | 0.9718 | 1.636 | axum / kxed |
| PASS | S4-plain | 1.1280 | 1.669 | plain / kxed |
| PASS | S5 | 1.1267 | 1.579 | axum / kxed |
| PASS | S7 | 0.9883 | 1.647 | tokio / kxed |
| PASS | S10 | 1.2755 | 2 | tokio / kxed |
| PASS | S13 | 0.2690 | 0.448 | B0 host round trip / S13 kxed |
| PASS | S15 | 2.6156 | 4.127 | tokio / kxed |
| PASS | kxed-gates run 1 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 2 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 3 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | S16 cpu_us_per_op | 63.51 | 75.00 | SURFACE_BUDGET median |
| PASS | S16 morph_bytes_per_event | 326.60 | 359.00 | SURFACE_BUDGET median |

## bench 明细：kxed-gates

```text
B0 host_round_trip=1.380e5/s latency=7.2us INFO-only bare-tokio-baseline
B1 4.821e6 tell/s
B2 1.016e5 ask/s
B3 2.239e6 tell/s
B4 observed=true accepted=255 latency=0.5us
B4b true
F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins=11
F1 storage=memory immediate_tasks=8192 rate=2.330e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=4.640e3/s
F2 delayed_tasks=512 admit=9.796e3/s cancel=5.495e3/s due_latency=59017.9us
F3 durable_map_reduce_partitions=512 rate=7.414e2/s max_inflight=16 per_root_max=[8, 8, 2] cancelled_completed=2
FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started=1 cancel_requests=514 local_routes=8707 remote_routes=0
FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8
CAPACITY_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9}],"launcher":"local","launcher_settings":null,"levels":[1,2,4,8,10],"start_delay_ms":750,"trials":3}
CAP N=1 trials=3 workers=1 http=31118 http_ratio=1.000 tell=2950227 tell_ratio=1.000 cpu=427130368 cpu_ratio=1.000 ask=27873 ask_ratio=1.000 min_worker_http=31022 min_worker_tell=2948197 min_worker_cpu=427028224 min_worker_ask=26895
CAP N=2 trials=3 workers=2 http=45671 http_ratio=1.468 tell=6068940 tell_ratio=2.057 cpu=843534592 cpu_ratio=1.975 ask=53510 ask_ratio=1.920 min_worker_http=22460 min_worker_tell=2978347 min_worker_cpu=421262336 min_worker_ask=26602
CAP N=4 trials=3 workers=4 http=64876 http_ratio=2.085 tell=11984937 tell_ratio=4.062 cpu=1642843136 cpu_ratio=3.846 ask=98193 ask_ratio=3.523 min_worker_http=14646 min_worker_tell=2941710 min_worker_cpu=404869120 min_worker_ask=24309
CAP N=8 trials=3 workers=8 http=66114 http_ratio=2.125 tell=20306587 tell_ratio=6.883 cpu=3304395264 cpu_ratio=7.736 ask=162250 ask_ratio=5.821 min_worker_http=2663 min_worker_tell=1391855 min_worker_cpu=300170752 min_worker_ask=10973
CAP N=10 trials=3 workers=10 http=70595 http_ratio=2.269 tell=27292626 tell_ratio=9.251 cpu=4172582656 cpu_ratio=9.769 ask=182084 ask_ratio=6.533 min_worker_http=5795 min_worker_tell=2333337 min_worker_cpu=409646080 min_worker_ask=14390
CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials=3 median
GATES PASS
```

## bench 明细：kxed-orchestrator N=10

```text
ORCH_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9},{"cpuset":null,"host":"127.0.0.1","index":10}],"late_nodes":2,"late_slots":1,"launcher":"local","launcher_settings":null,"nodes":10,"startup_allowance_ms":0,"startup_allowance_scope":"announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged"}
O1 1765ms
O1b sessions=9
O2 ok=1517468 busy=3818032 errors=0 received_delta=1517468 max_busy=80us
O3 ok=98566 busy=0 errors=0 p50=155us p99=375us
O1c 1670ms
O4s 12ms
O4 3739ms
O4u before_ok=1 holder_delta=1 after_no_route=1 routes_after=0
O5 ok=908529 errors=0 received_delta=908529
O4b 3485ms
O6 11ms
ORCH PASS
```

## bench 明细：kxed-surfaces N=1

```text
SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":107251.83643534083,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":120125.9947702389,"mode":"jwt","n":1,"ratio_vs_kxed":1.1200367169718306,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":129172.16737174812,"mode":"plain","n":1,"ratio_vs_kxed":1.2043818704178781,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S4","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":12608.232349407243,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":13813.254923159166,"mode":"axum","n":1,"ratio_vs_kxed":1.0955742676972935,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S6","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":122926.06113467144,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":137519.57806316964,"mode":"tokio","n":1,"ratio_vs_kxed":1.118717843830612,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S8","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":92546.90863998939,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S9","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":5341.784828603889,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":65410.09511677409,"mode":"memory","n":1,"ratio_vs_kxed":12.244988747304046,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":513968.57181738527,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S13","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":1800137.7083085035,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":2041766.9639580988,"mode":"moka","n":1,"ratio_vs_kxed":1.1342282062835303,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S17","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":15007.554443938858,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":15373.354363170396,"mode":"sea-orm","n":1,"ratio_vs_kxed":1.0243743856201217,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_THRESHOLD {"reason":"hosts are Mac17,6/18 vCPU via local; floors are calibrated on c7gd.medium via ssh","surface":"S19","verdict":"UNKNOWN"}
SURFACE_SUMMARY {"median_ops_per_second":3000.4605871697245,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S24"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"sort_server_us","median":5508.0392167770415,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"page_server_us","median":5405.859359893758,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"filter_server_us","median":5384.811487566607,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106500.0,"key":"sort_bytes","median":70672.46009594417,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106800.0,"key":"page_bytes","median":70915.24878264719,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106600.0,"key":"filter_bytes","median":70700.48214285714,"surface":"S24","verdict":"PASS"}
SURFACES THRESHOLDS UNKNOWN
SURFACES PASS
```

## bench 明细：kxed-saturate run 1

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3637776 mem_early_max=13025856 mem_late_max=11698752 mem_quarter_medians=12960320/13009472/11682368/11452992 mem_after=11190848 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=904086 rejected=138587 p50_us=113 p99_us=22070 p999_us=163142 mem_base=13288024 mem_early_max=39633520 mem_late_max=41845360 mem_quarter_medians=30589552/38175344/40796784/41435760 mem_after=41845360 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 2

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3686928 mem_early_max=12894784 mem_late_max=12616256 mem_quarter_medians=12845632/12550720/12190272/11797056 mem_after=11813440 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=600291 rejected=94289 p50_us=119 p99_us=23173 p999_us=253087 mem_base=12599920 mem_early_max=38339208 mem_late_max=40583816 mem_quarter_medians=30622344/32555656/37962376/38535816 mem_after=38634120 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 3

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3605008 mem_early_max=12960320 mem_late_max=11256384 mem_quarter_medians=12894784/12010048/11256384/11141696 mem_after=10961472 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=696886 rejected=108923 p50_us=113 p99_us=23173 p999_us=198300 mem_base=13173336 mem_early_max=39387760 mem_late_max=39993968 mem_quarter_medians=30966384/37683824/39436912/39567984 mem_after=39993968 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```
