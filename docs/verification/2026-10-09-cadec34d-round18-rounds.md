# 2026-10-09 本机 cadec34d 第 18 轮定向轮次

本记录收录第 18 轮改动涉及的真实库定向轮次与告警规则单测：Fly 参考账户服务的满额指标 `kxed_fly_login_limit_saturated_total` 与 warn 限频、启动对账取消计数 `kxed_task_cron_reconcile_retired_total`，以及 `prometheus-overload.yaml` 与 `prometheus-delivery.yaml` 新增的两条告警。

| 项 | 结论 |
| --- | --- |
| 真实库轮次 | fly（pg）、task-sql（pg）PASS |
| 告警规则单测 | `deploy/observability` 全部 11 个 `*.test.yaml` 经本机 promtool 3.5.0 PASS |
| 未运行 | MySQL、TiDB 的 task-sql 与 fly；task-kv（Redis、Valkey，对账计数在 Redis 存储上走同一段 service 代码，没有真实库运行）；`release --only deploy-static`（固定 digest 的 Prometheus 3.14.0 promtool）；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `cadec34d`，工作区含第 18 轮未提交改动 |
| 主机 | macOS，arm64 |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `kxed-test-pg`；轮次结束后停掉 |

## 真实库轮次

| 轮次 | 后端 | 结果 | 用例 |
| --- | --- | --- | --- |
| fly | PostgreSQL | PASS | `shared_database_account_service` 与 `shared_database_standard_crud_queries_and_scopes` 2 个，含账户维度满额后 `kxed_fly_login_limit_saturated_total{limit="account"}` 计数的断言，22.0 秒 |
| task-sql | PostgreSQL | PASS | 331 个，含 `cron_named::reconciliation_cancels_only_app_plans_that_are_no_longer_declared` 对 `kxed_task_cron_reconcile_retired_total` 的断言，63.1 秒 |

## 告警规则

| 文件 | 结果 | 说明 |
| --- | --- | --- |
| `prometheus-dependency.test.yaml` | PASS | 新增 `KxedFlyLoginLimitSaturated` 的未增长静默、增长后成立与窗口过后静默三段；fixture 含首个样本就非零的序列（首次满额时序列才出现）与首个样本非零后继续增长的序列，两者都只成立一条告警 |
| `prometheus-delivery.test.yaml` | PASS | 新增 `KxedCronPlansRetiredAtStart` 的同样三段；fixture 含首个样本就非零的序列（对账在首次抓取前完成的新 instance）与首个样本非零后继续增长的序列 |
| 其余 9 个 `*.test.yaml` | PASS | 规则文件改动后回归 |

两条告警的表达式是 `increase(..) > 0 or (.. > 0 unless .. offset <窗口>)`：把两条表达式改回只有 `increase` 再跑同一组 fixture，两个文件都 FAIL：首个样本就非零且之后不变的序列（delivery 的 `_x6 2x29` 在 8m、dependency 的 `_x3 1x10` 在 4m）没有告警，`unless offset` 分支覆盖这种序列。同一 instance 标签重启后计数与重启前相等时，两条分支都不成立，instance 固定的拓扑（compose 固定容器名、EC2 localhost 抓取）会漏掉这种重启。

## 命令

```bash
docker compose up -d --wait pg
cargo xtask services rounds --sql pg --only fly
cargo xtask services rounds --sql pg --only task-sql
docker compose stop pg
cd deploy/observability && mise x aqua:prometheus/prometheus@3.5.0 -- promtool test rules <每个 *.test.yaml>
```
