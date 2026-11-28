//! `./app rpc php`：从 `./app rpc describe` 的描述文件生成 PHP 客户端，一个 `.php` 文件。
//! 本 crate 不实现 `Plugin`，不链接 `/_rpc` 运行时，只登记这一条命令。

mod emit;
mod names;
mod shape;
mod types;

pub use emit::generate;

use kxed_core::command::{usage_error, Command, Output};
use kxed_core::{AppCtx, AppErr};
use kxed_procedure::description::{read_document, write_or_check};
use std::path::PathBuf;

#[derive(Command)]
#[command(
    name = "rpc php",
    offline,
    about = "Generate the PHP client from ./app rpc describe output",
    long_about = "Usage: ./app rpc php [--namespace 'App\\Rpc'] server.json out/KxedRpc.php. The client class is named after the output file. It needs PHP 8.2 and a PSR-18 HTTP client with PSR-17 request and stream factories. With --check nothing is written and the command fails when the file differs from what the description produces."
)]
struct RpcPhp {
    #[arg(
        long,
        value_name = "NAME",
        help = "PHP namespace of the generated classes"
    )]
    namespace: Option<String>,
    #[arg(
        long,
        help = "Compare with the existing file instead of writing it; fail when they differ"
    )]
    check: bool,
    #[arg(value_name = "SERVER_JSON", help = "Output of ./app rpc describe")]
    server: PathBuf,
    #[arg(
        value_name = "OUT_PHP",
        help = "Path of the generated .php file; its name is the client class name"
    )]
    out: PathBuf,
}

impl Command for RpcPhp {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        if self
            .out
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("php")
        {
            return Err(usage_error("the output file must end with .php"));
        }
        let class = self
            .out
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        let document = read_document(&self.server)?;
        let source = generate(&document, self.namespace.as_deref(), &class).map_err(usage_error)?;
        write_or_check(&self.out, &source, self.check, "rpc php")
    }
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}

#[cfg(test)]
mod tests {
    use super::generate;
    use serde_json::json;

    #[test]
    fn union_discriminator_quotes_are_escaped_and_hostile_type_names_are_refused() {
        let doc = json!({
            "api_version": 1,
            "procedures": [{
                "name": "orders.check",
                "kind": "query",
                "stream": false,
                "description": "",
                "input": {
                    "root": { "$ref": "#/components/schemas/Payload" },
                    "types": {
                        "Payload": {
                            "oneOf": [{
                                "type": "object",
                                "required": ["k'ind"],
                                "properties": {
                                    "k'ind": { "type": "string", "const": "a" }
                                }
                            }]
                        }
                    }
                },
                "output": { "root": { "type": "null" }, "types": {} }
            }]
        });
        let php = generate(&doc, None, "Client").unwrap();
        assert!(php.contains("'unknown k\\'ind: '"), "{php}");

        let bad_type = json!({
            "api_version": 1,
            "procedures": [{
                "name": "orders.check",
                "kind": "query",
                "stream": false,
                "description": "",
                "input": {
                    "root": { "$ref": "#/components/schemas/Evil;system('id')//" },
                    "types": {
                        "Evil;system('id')//": { "type": "object", "properties": { "x": { "type": "string" } } }
                    }
                },
                "output": { "root": { "type": "null" }, "types": {} }
            }]
        });
        assert!(generate(&bad_type, None, "Client").is_err());
    }
}
