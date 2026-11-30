//! `./app vite plugin` 由这个 crate 登记；facade 引用它，命令才随 `vite` feature 编进 binary。

pub use kxed_plugins::vite::{plugin_rev, plugin_source, PLUGIN_REV, PLUGIN_SOURCE};
