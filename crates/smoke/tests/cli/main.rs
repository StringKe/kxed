#![cfg(unix)]
//! 编译出的 kxed-smoke 当作运维命令行执行：退出码、stdout 与 stderr 就是合同，服务进程与命令进程共用一份 SQLite Task 存储。

mod catalog;
mod config;
mod control;
mod cron;
mod dead_letters;
mod entry;
mod exits;
mod help;
mod limits;
mod maintenance;
mod queue_concurrency;
mod service;
mod signals;
mod stat;
#[cfg(any(
    feature = "task-postgres",
    feature = "task-mysql",
    feature = "task-redis"
))]
mod storage_outage;
#[allow(dead_code)]
mod support;
mod tasks;
mod without_main;
