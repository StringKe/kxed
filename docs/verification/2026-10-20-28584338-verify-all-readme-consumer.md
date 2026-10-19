# 2026-10-20 本机 28584338 verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `28584338ff38f639320d2d0c9ce7c19ff8283e42` |
| 命令 | `cargo xtask verify-all --only readme-consumer` |
| 总耗时 | 41s |
| 结论 | 局部运行（只含 readme-consumer，其余阶段 SKIP，不是完整 verify-all）：PASS 1，FAIL 0，UNKNOWN 0，SKIP 8 |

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
| `kxed-test-mysql-faketime:local` | `sha256:d1a3c807e4ddaaf1ff72cafc362b09852f8dd47126facf3eead87c12aa28a9f1` |
| `kxed-test-netfilter:local` | `sha256:61e1b68a343dd3aae7a2002d8d2f371a86c6a0c36a7becd8e7ee5cc26bcdedec` |
| `kxed-test-postgres-faketime:local` | `sha256:8f813be38b82942836ace26839014c9885c2fc32c5934af58da40c30cbd64747` |
| `kxed-test-valkey-faketime:local` | `sha256:d50178e45ccf398882874d65c23650121c50def52e6dbcc16983e6c25af2b003` |
| `pkg.sup-any.com/dockerhub/library/mysql:8.4.11` | `sha256:6ea90827b1100f8f2ae306a539f86d2c264a26ed435a2a9f75551dd5c3aeb242` |
| `pkg.sup-any.com/dockerhub/library/postgres:18.6-alpine` | `sha256:77f585114c32fbca283dc835b0596f4e52b51b4c6662d7810b2f4084f60a1873` |
| `pkg.sup-any.com/dockerhub/library/redis:8.10.1-alpine` | `sha256:ef216d85ec44f4fdf7c0e6df2d1757a4734ed32fbb278cabd3181b5a27353b79` |
| `pkg.sup-any.com/dockerhub/pingcap/tidb:v8.5.8` | `sha256:df168c764bf2dfdb166dc37a5c3b0e210d29d5f3ab2d33317fd0fdf7b32037f5` |
| `pkg.sup-any.com/dockerhub/rustfs/rustfs:1.0.1` | `sha256:1803faef57627e2d9c2e7d89d655d712ddded5389040054987163043fecb6a3c` |
| `pkg.sup-any.com/dockerhub/valkey/valkey:9.0.4-alpine` | `sha256:107b203169a20ef7c87548c157f4e4a833dbbbd20fefd3a26740b7f98ac80216` |

## gate

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | gate | 0s | excluded by --only or --skip | `cargo xtask verify-all --only gate` |

## release

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | release | 0s | excluded by --only or --skip | `cargo xtask verify-all --only release` |

## bench

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | bench | 0s | excluded by --only or --skip | `cargo xtask verify-all --only bench` |

## deploy

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | deploy | 0s | excluded by --only or --skip | `cargo xtask verify-all --only deploy` |

## services-up

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | services-up | 0s | excluded by --only or --skip | `cargo xtask verify-all --only services-up` |

## rounds

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | rounds | 0s | excluded by --only or --skip | `cargo xtask verify-all --only rounds` |

## fuzz

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | fuzz | 0s | excluded by --only or --skip | `cargo xtask verify-all --only fuzz` |

## reliability

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| SKIP | reliability | 0s | excluded by --only or --skip | `cargo xtask verify-all --only reliability` |

## readme-consumer

| 结论 | 步骤 | 耗时 | 说明 | 复现 |
| --- | --- | --- | --- | --- |
| PASS | readme-consumer | 41s |  | `cargo xtask readme-consumer --rev 28584338ff38f639320d2d0c9ce7c19ff8283e42 --out <dir>` |
