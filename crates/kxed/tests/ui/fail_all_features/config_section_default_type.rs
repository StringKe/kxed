use kxed::prelude::*;
use std::net::SocketAddr;

/// 数字、`bool` 与 `String` 之外的字段，缺省值经 `From` 转换：字段类型没有对应的 `From` 时由 rustc 报这条约束。
#[derive(Deserialize, ConfigSection)]
struct ListenConfig {
    #[config(default = "127.0.0.1:8080")]
    bind: SocketAddr,
}

fn main() {}
