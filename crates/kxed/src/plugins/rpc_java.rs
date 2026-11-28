//! `./app rpc java` 由这个 crate 登记；facade 引用它，命令才随 `rpc-java` feature 编进 binary。

pub use kxed_plugins::rpc_java::generate;
