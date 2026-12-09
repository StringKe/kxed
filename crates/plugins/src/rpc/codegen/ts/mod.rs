//! `./app rpc ts`：从 `./app rpc describe` 的描述文件生成带类型的 TS 客户端 `kxed-rpc.ts`。
//! 本 crate 不实现 `Plugin`，不链接 `/_rpc` 运行时，只登记这一条命令；生成物内嵌 `client/src/runtime.ts`。

mod emit;
mod types;

pub use emit::{generate, generate_with, RpcTarget, RpcTsOptions};
pub use types::RpcInt64Mode;

use kxed_core::command::{usage_error, Command, Output};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::description::{read_document, write_or_check};
use std::path::{Path, PathBuf};

/// 生成物的运行时部分：与页面里 `$kxed.rpc` 同一份源码。
pub const RUNTIME: &str = include_str!("../../../../assets/rpc-ts/client/src/runtime.ts");
/// 错误载荷与 `RpcError`，生成物里排在 [`RUNTIME`] 之前。
pub const ERRORS: &str = include_str!("../../../../assets/rpc-ts/client/src/errors.ts");
/// WebSocket 传输与自动选择，生成物里排在 [`RUNTIME`] 之前。
pub const WS: &str = include_str!("../../../../assets/rpc-ts/client/src/ws.ts");

/// 三个源文件合成一个自包含模块：去掉指向 `./errors` 与 `./runtime` 的 import 与再导出。
pub(crate) fn runtime_source() -> String {
    let strip = |source: &str| -> String {
        source
            .lines()
            .filter(|line| !line.contains("from './errors'") && !line.contains("from './runtime'"))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    format!("{ERRORS}\n{}\n{}", strip(WS), strip(RUNTIME))
}

#[derive(Command)]
#[command(
    name = "rpc ts",
    offline,
    about = "Generate the typed TypeScript client from ./app rpc describe output",
    long_about = "Usage: ./app rpc ts [--target web|desktop] [--int64 number|string] [--check] <server.json|-> [desktop.json] <out.ts|->. Pass `-` for server to read from stdin or for out to write to stdout (not allowed with --check). The target only decides which procedures are included; pick the transport when creating the client: createRpc({ transport: fetchTransport(baseUrl) }), wsTransport(url), autoTransport(ws, http) or tauriTransport(). Pass --int64 string to map i64/u64 fields to TypeScript string instead of number. With --check nothing is written and the command fails when the file differs from what the description produces."
)]
struct RpcTs {
    #[arg(
        long,
        value_name = "web|desktop",
        help = "Which procedures to include; desktop also reads the desktop description"
    )]
    target: Option<RpcTarget>,
    #[arg(
        long,
        value_name = "number|string",
        help = "How i64/u64 fields map in TypeScript (default: number)"
    )]
    int64: Option<RpcInt64Mode>,
    #[arg(
        long,
        help = "Compare with the existing file instead of writing it; fail when they differ"
    )]
    check: bool,
    #[arg(
        required,
        value_name = "FILE",
        help = "server.json (or `-` for stdin), then desktop.json for --target desktop, then the output path (or `-` for stdout)"
    )]
    files: Vec<PathBuf>,
}

impl Command for RpcTs {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let target = self.target.unwrap_or_default();
        let int64 = self.int64.unwrap_or_default();
        let (inputs, out) = match (target, self.files.as_slice()) {
            (RpcTarget::Web, [server, out]) => (vec![server], out),
            (RpcTarget::Desktop, [server, desktop, out]) => (vec![server, desktop], out),
            (RpcTarget::Desktop, [server, out]) => (vec![server], out),
            _ => return Err(usage_error("expected <server.json|-> [desktop.json] <out.ts|->; desktop.json only with --target desktop")),
        };
        if inputs
            .iter()
            .filter(|path| path.as_path() == Path::new("-"))
            .count()
            > 1
        {
            return Err(usage_error(
                "cannot read more than one description document from stdin",
            ));
        }
        let documents = inputs
            .iter()
            .map(|path| read_document(path))
            .collect::<Result<Vec<_>, _>>()?;
        let options = RpcTsOptions::new().with_target(target).with_int64(int64);
        let source =
            generate_with(&documents[0], documents.get(1), options).map_err(usage_error)?;
        write_or_check(out, &source, self.check, "rpc ts")
    }
}

#[cfg(doctest)]
mod readme_examples {}
