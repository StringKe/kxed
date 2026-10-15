# 2026-10-15 本机 47980d6d verify-all

| 项 | 值 |
| --- | --- |
| 代码身份 | `47980d6d13b9085297ed3e24376e67bc65d8b346` |
| 命令 | `cargo xtask verify-all --only readme-consumer` |
| 总耗时 | 57s |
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
| `kxed-test-mysql-faketime:local` | `sha256:bc6d3d62b371acbb3029ce2e959fd0624bb282c3b0d3e9d0362e9b600525cf78` |
| `kxed-test-netfilter:local` | `sha256:d062d913cd676c404b6277b4a454ac3474b7aad9fe3f3abc189293c9d2306783` |
| `kxed-test-postgres-faketime:local` | `sha256:f0d28c81e8cf789f57e49f95b19c07ee6c9e5a92fa36af68f023db4b2eebc358` |
| `kxed-test-valkey-faketime:local` | `sha256:c83c472b76a1a7a5540e811668a8fadf48637bdb75e1b5a8a15365f76551d857` |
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
| PASS | readme-consumer | 56s |  | `cargo xtask readme-consumer --rev 47980d6d13b9085297ed3e24376e67bc65d8b346 --out <dir>` |
