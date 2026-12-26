#![cfg(feature = "task-sqlite")]

mod activation;
mod admission;
mod audit;
mod checkpoint;
mod claim_locking;
mod concurrent_index;
mod connection;
mod contract;
mod cron_catalog;
mod cron_named;
mod cron_policy;
mod cron_service;
mod cron_store;
mod cron_upgrade;
mod cross_cluster;
mod dead_letter;
mod dead_letter_failure;
mod dead_letter_replay;
mod encrypted;
mod encrypted_graph;
mod envelope_upgrade;
mod exclusive_map;
mod faults;
mod followers;
mod graph_service;
mod graph_store;
mod group_commit;
mod idempotent_retry;
mod leases;
mod limits;
mod linked;
mod metrics;
mod name_census;
mod notifications;
mod operations;
mod outbox;
mod overloaded;
mod ownership;
mod paused;
mod permanent;
mod policy;
mod pool_exhaustion;
mod priority;
#[cfg(unix)]
mod process;
mod queue_wait;
mod queues;
mod retry_release;
mod rolling_drain;
mod routing;
mod row_lock;
mod scheduling;
mod schema;
mod server_clock;
mod service;
mod settlement;
mod storage_scope;
mod submit_all;
mod support;
mod unexplained;
mod unique_prune;
mod within_statements;

#[path = "../storage_contract/mod.rs"]
mod storage_contract;
#[cfg(unix)]
use storage_contract::cron_process_scenario;
use storage_contract::{
    cron_catalog_alias, cron_catalog_scenario, cron_model, dead_letter_round, names,
    pause_scenario, service_support,
};
