//! `./app rpc ts` 由这个 crate 登记；facade 引用它，命令才随 `rpc-ts` feature 编进 binary。

pub use kxed_plugins::rpc_ts::{
    generate, generate_with, RpcInt64Mode, RpcTarget, RpcTsOptions, ERRORS, RUNTIME, WS,
};
