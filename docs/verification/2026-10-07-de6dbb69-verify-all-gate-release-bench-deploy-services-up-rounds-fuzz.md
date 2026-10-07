# 2026-10-07 本机 de6dbb69 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `de6dbb697c11d63c36004c5a744ee91570f19614` |
| 命令 | `cargo xtask verify-all --skip reliability` |
| 总耗时 | 4382s |
| 结论 | 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 112，FAIL 3，UNKNOWN 0，SKIP 1 |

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
| `kxed-test-mysql-faketime:local` | `sha256:ec7478b8efe6ad7abd0dd8415671a8a1de424865809e025031a4e55ae1d963f4` |
| `kxed-test-netfilter:local` | `sha256:a05786d9798498a2fa9e51005de7e83db8a392e23c7191d8aa18d0b36780a66a` |
| `kxed-test-postgres-faketime:local` | `sha256:5ccda72b1df68a9e10228d0755afd49c54a7892d748d2c3b277097672ea78cba` |
| `kxed-test-valkey-faketime:local` | `sha256:52d1423f91c07173bc3b0327fe708d6a6227bb70727015fe0e43171748833897` |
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
| PASS | docs-check | 4s |  | `cargo xtask gate --only docs-check` |
| PASS | advisory | 6s |  | `cargo xtask gate --only advisory` |
| PASS | fuzz-check | 1s |  | `cargo xtask gate --only fuzz-check` |
| PASS | clippy | 1s |  | `cargo xtask gate --only clippy` |
| PASS | test-build | 1s |  | `cargo xtask gate --only test-build` |
| PASS | test | 73s |  | `cargo xtask gate --only test` |
| PASS | doctest | 10s |  | `cargo xtask gate --only doctest` |
| PASS | examples-and-guides | 62s |  | `cargo xtask gate --only examples-and-guides` |
| PASS | browser-check | 1s |  | `cargo xtask gate --only browser-check` |
| PASS | browser-test | 6s |  | `cargo xtask gate --only browser-test` |
| PASS | browser-bundle | 0s |  | `cargo xtask gate --only browser-bundle` |
| PASS | browser-assets-clean | 0s |  | `cargo xtask gate --only browser-assets-clean` |
| PASS | smoke-build | 1s |  | `cargo xtask gate --only smoke-build` |
| PASS | cluster-smokes | 26s |  | `cargo xtask gate --only cluster-smokes` |
| PASS | browser-regression | 34s |  | `cargo xtask gate --only browser-regression` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | package | 127s |  | `cargo xtask release --only package` |
| PASS | license | 1s |  | `cargo xtask release --only license` |
| PASS | rustdoc | 56s |  | `cargo xtask release --only rustdoc` |
| PASS | compose | 2s |  | `cargo xtask release --only compose` |
| PASS | deploy-static | 18s |  | `cargo xtask release --only deploy-static` |
| PASS | perf-smoke | 617s |  | `cargo xtask release --only perf-smoke` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | build | 28s |  | `cargo build --locked --release -p kxed-bench --bins` |
| PASS | kxed-gates | 58s | GATES PASS | `./target/release/kxed-gates` |
| PASS | kxed-orchestrator N=10 | 17s | ORCH PASS | `KXED_N=10 ./target/release/kxed-orchestrator` |
| PASS | kxed-surfaces N=1 | 653s | SURFACES PASS | `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24` |
| PASS | kxed-saturate run 1 | 250s | SATURATE PASS | `./target/release/kxed-saturate L17 L49-search` |
| FAIL | kxed-saturate run 2 | 250s | SAT L49-search accepted=789048 rejected=121759 p50_us=113 p99_us=22070 p999_us=208215 mem_base=11485784 mem_early_max=39289456 mem_late_max=39535216 mem_quarter_medians=31343216/38191728/39273072/39207536 mem_after=39223920 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL; SAT L49-search FAIL 1 unexpected load errors, first: relay round: search engine is unavailable | `./target/release/kxed-saturate L17 L49-search` |
| FAIL | kxed-saturate run 3 | 252s | SAT L49-search accepted=552973 rejected=87407 p50_us=113 p99_us=23173 p999_us=265742 mem_base=13533784 mem_early_max=36389488 mem_late_max=39617136 mem_quarter_medians=28344944/35488368/36536944/39076464 mem_after=39453296 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL; SAT L49-search FAIL 5 unexpected load errors, first: update: Query Error: error returned from database: (code:... | `./target/release/kxed-saturate L17 L49-search` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | image | 53s |  | `cargo xtask verify-all --only deploy` |
| PASS | compose-n1 | 8s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh n1` |
| PASS | compose-nginx | 36s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh nginx` |
| PASS | compose-caddy | 21s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh caddy` |
| PASS | compose-split | 19s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh split` |
| PASS | compose-full-stack | 49s |  | `KXED_IMAGE=kxed-full-backend:local deploy/compose/smoke.sh full-stack` |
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
| PASS | task-sql pg | 62s |  | `cargo xtask services rounds --only task-sql --sql pg` |
| PASS | task-sql mysql | 52s |  | `cargo xtask services rounds --only task-sql --sql mysql` |
| PASS | task-sql tidb | 54s |  | `cargo xtask services rounds --only task-sql --sql tidb` |
| PASS | task-sql-pause pg | 55s |  | `cargo xtask services rounds --only task-sql-pause --sql pg` |
| PASS | task-sql-pause mysql | 56s |  | `cargo xtask services rounds --only task-sql-pause --sql mysql` |
| PASS | task-sql-clock pg | 4s |  | `cargo xtask services rounds --only task-sql-clock --sql pg` |
| PASS | task-sql-clock mysql | 8s |  | `cargo xtask services rounds --only task-sql-clock --sql mysql` |
| PASS | task-sql-blackhole pg | 10s |  | `cargo xtask services rounds --only task-sql-blackhole --sql pg` |
| PASS | task-sql-blackhole mysql | 13s |  | `cargo xtask services rounds --only task-sql-blackhole --sql mysql` |
| PASS | seaorm pg | 4s |  | `cargo xtask services rounds --only seaorm --sql pg` |
| PASS | seaorm mysql | 4s |  | `cargo xtask services rounds --only seaorm --sql mysql` |
| FAIL | seaorm tidb | 1s | cargo test --locked -p kxed-plugin-seaorm --no-default-features --features mysql --lib --test audit -- --ignored returned exit status: 101 | `cargo xtask services rounds --only seaorm --sql tidb` |
| PASS | auth pg | 10s |  | `cargo xtask services rounds --only auth --sql pg` |
| PASS | auth mysql | 3s |  | `cargo xtask services rounds --only auth --sql mysql` |
| PASS | auth tidb | 3s |  | `cargo xtask services rounds --only auth --sql tidb` |
| PASS | fly pg | 8s |  | `cargo xtask services rounds --only fly --sql pg` |
| PASS | fly mysql | 7s |  | `cargo xtask services rounds --only fly --sql mysql` |
| PASS | fly tidb | 5s |  | `cargo xtask services rounds --only fly --sql tidb` |
| PASS | session-sql pg | 4s |  | `cargo xtask services rounds --only session-sql --sql pg` |
| PASS | session-sql mysql | 2s |  | `cargo xtask services rounds --only session-sql --sql mysql` |
| PASS | session-sql tidb | 0s |  | `cargo xtask services rounds --only session-sql --sql tidb` |
| PASS | search-db pg | 6s |  | `cargo xtask services rounds --only search-db --sql pg` |
| PASS | search-db mysql | 22s |  | `cargo xtask services rounds --only search-db --sql mysql` |
| PASS | search-db tidb | 37s |  | `cargo xtask services rounds --only search-db --sql tidb` |
| PASS | search-sync pg | 30s |  | `cargo xtask services rounds --only search-sync --sql pg` |
| PASS | search-sync mysql | 28s |  | `cargo xtask services rounds --only search-sync --sql mysql` |
| PASS | search-sync tidb | 27s |  | `cargo xtask services rounds --only search-sync --sql tidb` |
| PASS | session pg | 4s |  | `cargo xtask services rounds --only session --sql pg` |
| PASS | redis pg | 2s |  | `cargo xtask services rounds --only redis --sql pg` |
| PASS | security-shared pg | 2s |  | `cargo xtask services rounds --only security-shared --sql pg` |
| PASS | plugin-stack pg | 17s |  | `cargo xtask services rounds --only plugin-stack --sql pg` |
| PASS | task-kv redis | 290s |  | `cargo xtask services rounds --only task-kv --kv redis` |
| PASS | task-kv valkey | 288s |  | `cargo xtask services rounds --only task-kv --kv valkey` |
| PASS | cache redis | 13s |  | `cargo xtask services rounds --only cache --kv redis` |
| PASS | cache valkey | 10s |  | `cargo xtask services rounds --only cache --kv valkey` |
| PASS | upload-s3 rustfs | 8s |  | `cargo xtask services rounds --only upload-s3 --s3 rustfs` |
| PASS | search-engines pg | 30s |  | `cargo xtask services rounds --only search-engines --sql pg` |
| PASS | redis-cluster pg | 36s |  | `cargo xtask services rounds --only redis-cluster --sql pg` |
| PASS | redis-sentinel pg | 36s |  | `cargo xtask services rounds --only redis-sentinel --sql pg` |
| PASS | services stop | 3s |  | `docker compose --profile storage --profile search --profile tidb stop pg mysql redis rustfs meili typesense clickhouse elasticsearch opensearch tidb` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | fuzz app_err_wire | 64s | app_err_wire execs=284932 cov=246 corp=146 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/app_err_wire.log | `cargo xtask fuzz run --seconds 60 --target app_err_wire` |
| PASS | fuzz canonical_path | 63s | canonical_path execs=283655 cov=142 corp=108 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/canonical_path.log | `cargo xtask fuzz run --seconds 60 --target canonical_path` |
| PASS | fuzz config_values | 64s | config_values execs=278491 cov=1674 corp=833 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/config_values.log | `cargo xtask fuzz run --seconds 60 --target config_values` |
| PASS | fuzz event_frame | 63s | event_frame execs=287412 cov=119 corp=50 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/event_frame.log | `cargo xtask fuzz run --seconds 60 --target event_frame` |
| PASS | fuzz fabric_frame | 64s | fabric_frame execs=1827891 cov=253 corp=85 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_frame.log | `cargo xtask fuzz run --seconds 60 --target fabric_frame` |
| PASS | fuzz fabric_gossip | 63s | fabric_gossip execs=918033 cov=266 corp=259 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip` |
| PASS | fuzz fabric_gossip_values | 63s | fabric_gossip_values execs=1372167 cov=429 corp=631 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_gossip_values.log | `cargo xtask fuzz run --seconds 60 --target fabric_gossip_values` |
| PASS | fuzz fabric_handshake | 64s | fabric_handshake execs=1689700 cov=361 corp=9 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_handshake.log | `cargo xtask fuzz run --seconds 60 --target fabric_handshake` |
| PASS | fuzz fabric_hello | 63s | fabric_hello execs=1847439 cov=53 corp=13 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_hello.log | `cargo xtask fuzz run --seconds 60 --target fabric_hello` |
| PASS | fuzz fabric_record | 62s | fabric_record execs=1645407 cov=611 corp=206 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fabric_record.log | `cargo xtask fuzz run --seconds 60 --target fabric_record` |
| PASS | fuzz fly_account_form | 62s | fly_account_form execs=141754 cov=1300 corp=232 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_account_form.log | `cargo xtask fuzz run --seconds 60 --target fly_account_form` |
| PASS | fuzz fly_table_cursor | 62s | fly_table_cursor execs=704774 cov=2339 corp=964 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/fly_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target fly_table_cursor` |
| PASS | fuzz forwarded_headers | 62s | forwarded_headers execs=269445 cov=310 corp=324 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/forwarded_headers.log | `cargo xtask fuzz run --seconds 60 --target forwarded_headers` |
| PASS | fuzz http_headers | 62s | http_headers execs=262859 cov=1552 corp=1055 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/http_headers.log | `cargo xtask fuzz run --seconds 60 --target http_headers` |
| PASS | fuzz livecell_client_message | 62s | livecell_client_message execs=270094 cov=1594 corp=1031 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_client_message.log | `cargo xtask fuzz run --seconds 60 --target livecell_client_message` |
| PASS | fuzz livecell_forward_wire | 62s | livecell_forward_wire execs=436818 cov=2834 corp=2273 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_forward_wire.log | `cargo xtask fuzz run --seconds 60 --target livecell_forward_wire` |
| PASS | fuzz livecell_locale | 62s | livecell_locale execs=267131 cov=1203 corp=857 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_locale.log | `cargo xtask fuzz run --seconds 60 --target livecell_locale` |
| PASS | fuzz livecell_relay_markup | 62s | livecell_relay_markup execs=437233 cov=314 corp=667 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_relay_markup.log | `cargo xtask fuzz run --seconds 60 --target livecell_relay_markup` |
| PASS | fuzz livecell_upload_headers | 62s | livecell_upload_headers execs=415603 cov=448 corp=386 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/livecell_upload_headers.log | `cargo xtask fuzz run --seconds 60 --target livecell_upload_headers` |
| PASS | fuzz presence_client_frame | 62s | presence_client_frame execs=278918 cov=141 corp=56 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/presence_client_frame.log | `cargo xtask fuzz run --seconds 60 --target presence_client_frame` |
| PASS | fuzz resident_wire | 62s | resident_wire execs=278924 cov=298 corp=163 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/resident_wire.log | `cargo xtask fuzz run --seconds 60 --target resident_wire` |
| PASS | fuzz sdui_markdown | 62s | sdui_markdown execs=249769 cov=3671 corp=3742 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_markdown.log | `cargo xtask fuzz run --seconds 60 --target sdui_markdown` |
| PASS | fuzz sdui_query_text | 62s | sdui_query_text execs=262356 cov=1373 corp=837 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_query_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_query_text` |
| PASS | fuzz sdui_rich_text | 62s | sdui_rich_text execs=232424 cov=4017 corp=2938 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_rich_text.log | `cargo xtask fuzz run --seconds 60 --target sdui_rich_text` |
| PASS | fuzz sdui_table_cursor | 62s | sdui_table_cursor execs=270145 cov=1316 corp=791 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/sdui_table_cursor.log | `cargo xtask fuzz run --seconds 60 --target sdui_table_cursor` |
| PASS | fuzz session_record | 62s | session_record execs=265733 cov=1799 corp=1343 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/session_record.log | `cargo xtask fuzz run --seconds 60 --target session_record` |
| PASS | fuzz task_control_wire | 62s | task_control_wire execs=806124 cov=1287 corp=919 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_control_wire.log | `cargo xtask fuzz run --seconds 60 --target task_control_wire` |
| PASS | fuzz task_remote_request | 61s | task_remote_request execs=845134 cov=785 corp=590 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_remote_request.log | `cargo xtask fuzz run --seconds 60 --target task_remote_request` |
| PASS | fuzz task_stored_record | 61s | task_stored_record execs=825491 cov=2304 corp=1061 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/task_stored_record.log | `cargo xtask fuzz run --seconds 60 --target task_stored_record` |
| PASS | fuzz tcp_length_prefix | 62s | tcp_length_prefix execs=284785 cov=129 corp=49 log=/Users/xiaobai/Code/SelfCode/kxed/fuzz/logs/tcp_length_prefix.log | `cargo xtask fuzz run --seconds 60 --target tcp_length_prefix` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## perf-smoke 明细

| 结论 | 项 | 实测 | 上限 | 口径 |
| --- | --- | ---: | ---: | --- |
| PASS | B1 | 0.0301 | 0.0437 | B0 host round trip / B1 |
| PASS | B2 | 1.3210 | 1.99 | B0 host round trip / B2 |
| PASS | B3 | 0.0616 | 0.0972 | B0 host round trip / B3 |
| PASS | F1 | 0.5339 | 0.936 | B0 host round trip / F1 |
| PASS | F1d | 59.8534 | 80.3 | F1 memory Task / F1d SQLite Task |
| PASS | S2-16K | 1.4864 | 2.343 | TCP / Fabric 16384B window 32 |
| PASS | S1 | 5.6263 | 8.449 | tokio / kxed |
| PASS | S2 | 0.5582 | 1.615 | tokio / kxed |
| PASS | S3 | 1.0723 | 1.636 | axum / kxed |
| PASS | S5 | 1.0950 | 1.611 | axum / kxed |
| PASS | S7 | 1.1257 | 1.659 | tokio / kxed |
| PASS | S10 | 1.2445 | 2 | tokio / kxed |
| PASS | S15 | 2.4647 | 4.127 | tokio / kxed |
| PASS | kxed-gates run 1 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 2 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | kxed-gates run 3 | GATES PASS | FAIL_CONTRACT 0 次；FAIL_RATE 多数通过 | kxed-gates --single-process |
| PASS | S16 cpu_us_per_op | 67.29 | 75.00 | SURFACE_BUDGET median |
| PASS | S16 morph_bytes_per_event | 326.53 | 359.00 | SURFACE_BUDGET median |

## bench 明细：kxed-gates

```text
B0 host_round_trip=1.343e5/s latency=7.4us INFO-only bare-tokio-baseline
B1 4.453e6 tell/s
B2 9.867e4 ask/s
B3 2.427e6 tell/s
B4 observed=true accepted=255 latency=0.2us
B4b true
F0 lifecycle=ready config=typed-cache security=active session=persistent auth=verified authz=verified guard_access=default,admin plugins=11
F1 storage=memory immediate_tasks=8192 rate=2.395e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=4.705e3/s
F2 delayed_tasks=512 admit=8.524e3/s cancel=5.778e3/s due_latency=57454.4us
F3 durable_map_reduce_partitions=512 rate=7.466e2/s max_inflight=16 per_root_max=[8, 8, 6] cancelled_completed=6
FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started=1 cancel_requests=514 local_routes=8711 remote_routes=0
FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8
CAPACITY_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9}],"launcher":"local","launcher_settings":null,"levels":[1,2,4,8,10],"start_delay_ms":750,"trials":3}
CAP N=1 trials=3 workers=1 http=28933 http_ratio=1.000 tell=2939094 tell_ratio=1.000 cpu=428198144 cpu_ratio=1.000 ask=28279 ask_ratio=1.000 min_worker_http=27128 min_worker_tell=2936695 min_worker_cpu=428023808 min_worker_ask=28083
CAP N=2 trials=3 workers=2 http=44618 http_ratio=1.542 tell=5919728 tell_ratio=2.014 cpu=841400064 cpu_ratio=1.965 ask=54745 ask_ratio=1.936 min_worker_http=21548 min_worker_tell=2917694 min_worker_cpu=409737472 min_worker_ask=26331
CAP N=4 trials=3 workers=4 http=62558 http_ratio=2.162 tell=12071566 tell_ratio=4.107 cpu=1672514304 cpu_ratio=3.906 ask=96023 ask_ratio=3.396 min_worker_http=12311 min_worker_tell=2931189 min_worker_cpu=404167936 min_worker_ask=23809
CAP N=8 trials=3 workers=8 http=69594 http_ratio=2.405 tell=20629595 tell_ratio=7.019 cpu=3289645056 cpu_ratio=7.683 ask=156075 ask_ratio=5.519 min_worker_http=6564 min_worker_tell=1688414 min_worker_cpu=224314624 min_worker_ask=10041
CAP N=10 trials=3 workers=10 http=63853 http_ratio=2.207 tell=26205491 tell_ratio=8.916 cpu=4158408960 cpu_ratio=9.711 ask=179509 ask_ratio=6.348 min_worker_http=5393 min_worker_tell=2365109 min_worker_cpu=412906240 min_worker_ask=14070
CAPACITY CONTRACT N2 HTTP/tell/CPU>=N1; N4/N8/N10 tell/CPU>=0.90*N1; ask=INFO-only; trials=3 median
GATES PASS
```

## bench 明细：kxed-orchestrator N=10

```text
ORCH_CONFIG {"instances":[{"cpuset":null,"host":"127.0.0.1","index":0},{"cpuset":null,"host":"127.0.0.1","index":1},{"cpuset":null,"host":"127.0.0.1","index":2},{"cpuset":null,"host":"127.0.0.1","index":3},{"cpuset":null,"host":"127.0.0.1","index":4},{"cpuset":null,"host":"127.0.0.1","index":5},{"cpuset":null,"host":"127.0.0.1","index":6},{"cpuset":null,"host":"127.0.0.1","index":7},{"cpuset":null,"host":"127.0.0.1","index":8},{"cpuset":null,"host":"127.0.0.1","index":9},{"cpuset":null,"host":"127.0.0.1","index":10}],"late_nodes":2,"late_slots":1,"launcher":"local","launcher_settings":null,"nodes":10,"startup_allowance_ms":0,"startup_allowance_scope":"announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged"}
O1 1669ms
O1b sessions=9
O2 ok=1428246 busy=3376555 errors=0 received_delta=1428246 max_busy=77us
O3 ok=99363 busy=0 errors=0 p50=153us p99=341us
O1c 1441ms
O4s 22ms
O4 3556ms
O4u before_ok=1 holder_delta=1 after_no_route=1 routes_after=0
O5 ok=874259 errors=0 received_delta=874259
O4b 3496ms
O6 22ms
ORCH PASS
```

## bench 明细：kxed-surfaces N=1

```text
SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":97816.11282934301,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":115014.74524151933,"mode":"jwt","n":1,"ratio_vs_kxed":1.1758261692752223,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":127286.11391144377,"mode":"plain","n":1,"ratio_vs_kxed":1.30127961774065,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":13953.256129025622,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":14748.251007492803,"mode":"axum","n":1,"ratio_vs_kxed":1.0569755812633175,"ratio_vs_n1":1.0,"surface":"S6"}
SURFACE_SUMMARY {"median_ops_per_second":137275.6366565006,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":137423.2196358241,"mode":"tokio","n":1,"ratio_vs_kxed":1.001075085010844,"ratio_vs_n1":1.0,"surface":"S8"}
SURFACE_SUMMARY {"median_ops_per_second":92240.50267688789,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_SUMMARY {"median_ops_per_second":6640.312042606275,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":65426.26246005049,"mode":"memory","n":1,"ratio_vs_kxed":9.852889749797233,"ratio_vs_n1":1.0,"surface":"S11"}
SURFACE_SUMMARY {"median_ops_per_second":489608.57664645836,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_SUMMARY {"median_ops_per_second":1674286.646380219,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":1914621.3769443298,"mode":"moka","n":1,"ratio_vs_kxed":1.1435445543830327,"ratio_vs_n1":1.0,"surface":"S17"}
SURFACE_SUMMARY {"median_ops_per_second":9851.351764002007,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":12052.092012103882,"mode":"sea-orm","n":1,"ratio_vs_kxed":1.2233947483373435,"ratio_vs_n1":1.0,"surface":"S19"}
SURFACE_SUMMARY {"median_ops_per_second":2711.2055329101045,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S24"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"sort_server_us","median":5976.469731125182,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"page_server_us","median":5990.034783585736,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":18000.0,"key":"filter_server_us","median":5969.884505144538,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106500.0,"key":"sort_bytes","median":70672.32148075987,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106800.0,"key":"page_bytes","median":70915.16170004885,"surface":"S24","verdict":"PASS"}
SURFACE_BUDGET {"ceiling":106600.0,"key":"filter_bytes","median":70700.48548140601,"surface":"S24","verdict":"PASS"}
SURFACES THRESHOLDS UNKNOWN
SURFACES PASS
```

## bench 明细：kxed-saturate run 1

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3670544 mem_early_max=12763712 mem_late_max=11846208 mem_quarter_medians=12583488/12599872/11846208/11354688 mem_after=11305536 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=1036009 rejected=157935 p50_us=113 p99_us=22070 p999_us=163142 mem_base=13501016 mem_early_max=37569136 mem_late_max=42369648 mem_quarter_medians=30114416/36881008/41337456/41812592 mem_after=42320496 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=PASS
SATURATE PASS
```

## bench 明细：kxed-saturate run 2

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3621392 mem_early_max=11764288 mem_late_max=11469376 mem_quarter_medians=11633216/11633216/11436608/9241152 mem_after=9257536 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=789048 rejected=121759 p50_us=113 p99_us=22070 p999_us=208215 mem_base=11485784 mem_early_max=39289456 mem_late_max=39535216 mem_quarter_medians=31343216/38191728/39273072/39207536 mem_after=39223920 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL
SAT L49-search FAIL 1 unexpected load errors, first: relay round: search engine is unavailable
```

## bench 明细：kxed-saturate run 3

```text
SAT L17 accepted=562 rejected=788 p50_us=1041743 p99_us=2507080 p999_us=2507080 mem_base=3637776 mem_early_max=13042240 mem_late_max=12255808 mem_quarter_medians=12829248/12321344/12255808/11862592 mem_after=11338304 fd_base=9 fd_early_max=9 fd_late_max=9 fd_after=9 result=PASS
SAT L49-search accepted=552973 rejected=87407 p50_us=113 p99_us=23173 p999_us=265742 mem_base=13533784 mem_early_max=36389488 mem_late_max=39617136 mem_quarter_medians=28344944/35488368/36536944/39076464 mem_after=39453296 fd_base=38 fd_early_max=42 fd_late_max=42 fd_after=42 result=FAIL
SAT L49-search FAIL 5 unexpected load errors, first: update: Query Error: error returned from database: (code: 5) database is locked
```
