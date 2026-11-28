//! `./app rpc java`：从 `./app rpc describe` 的描述文件生成 Java 客户端，一个 `.java` 文件。
//! 本 crate 不实现 `Plugin`，不链接 `/_rpc` 运行时，只登记这一条命令。

mod emit;
mod names;
mod types;

pub use emit::generate;

use kxed_core::command::{usage_error, Command, Output};
use kxed_core::{AppCtx, AppErr};
use kxed_procedure::description::{read_document, write_or_check};
use std::path::PathBuf;

#[derive(Command)]
#[command(
    name = "rpc java",
    offline,
    about = "Generate the Java client from ./app rpc describe output",
    long_about = "Usage: ./app rpc java [--package com.example.rpc] server.json out/KxedRpc.java. The class is named after the output file. It needs Jackson 3 (tools.jackson.core:jackson-databind) and Java 21. With --check nothing is written and the command fails when the file differs from what the description produces."
)]
struct RpcJava {
    #[arg(
        long,
        value_name = "NAME",
        help = "Java package of the generated class"
    )]
    package: Option<String>,
    #[arg(
        long,
        help = "Compare with the existing file instead of writing it; fail when they differ"
    )]
    check: bool,
    #[arg(value_name = "SERVER_JSON", help = "Output of ./app rpc describe")]
    server: PathBuf,
    #[arg(
        value_name = "OUT_JAVA",
        help = "Path of the generated .java file; its name is the class name"
    )]
    out: PathBuf,
}

impl Command for RpcJava {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let class = self
            .out
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        if self
            .out
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("java")
        {
            return Err(usage_error("the output file must end with .java"));
        }
        let document = read_document(&self.server)?;
        let source = generate(&document, self.package.as_deref(), &class).map_err(usage_error)?;
        write_or_check(&self.out, &source, self.check, "rpc java")
    }
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
