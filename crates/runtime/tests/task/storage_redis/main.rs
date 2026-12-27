#![cfg(feature = "task-redis")]

mod audit;
mod blackhole;
mod cancel_holds;
mod clock_jump;
mod config;
mod config_persistence;
mod contract;
mod control;
mod cron;
mod cron_catalog;
mod cron_named;
mod cron_process;
mod cron_upgrade;
mod dead_letter_replay;
mod drain;
mod foreign_format;
mod graph;
mod graph_service;
mod integrity;
mod late_writes;
mod lifecycle;
mod memory;
mod name_census;
mod overload;
mod paused;
mod persistence;
mod process;
mod reply_integrity;
mod reply_pairing;
mod retention;
mod server;
mod store;
mod support;
mod topology;

#[path = "../storage_contract/mod.rs"]
mod storage_contract;
#[cfg(unix)]
use storage_contract::cron_process_scenario;
use storage_contract::{
    cron_catalog_alias, cron_catalog_scenario, cron_model, dead_letter_round, names,
    pause_scenario, service_support,
};
