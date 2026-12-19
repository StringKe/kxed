//! `kxed-plugins::rollups` 全场景 SQLite 集成测试套件：覆盖共享引擎语义、防 OOM/熔断抗压、WriteGuard、ReportCutoff、FactFeed 与运维命令。

mod facts_and_cli;
mod guard_and_cutoff;
mod ledger;
mod lock_and_cluster;
mod marked_only;
mod resilience;
mod shared_engine_cases;
mod support;
