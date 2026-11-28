//! 应用维护模式：`./app down` 写入、HTTP 维护 stage 读取的状态。状态借 Task 存储的共享控制行在进程间传播。

pub use kxed_runtime::task::{Maintenance, MaintenanceError, MaintenanceSnapshot};
