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

/// 生成物的运行时核心部分：与页面里 `$kxed.rpc` 同一份源码。
pub const RUNTIME: &str = include_str!("../../../../assets/rpc-ts/client/src/runtime.ts");
/// 错误载荷与 `RpcError`，生成物里排在最前。
pub const ERRORS: &str = include_str!("../../../../assets/rpc-ts/client/src/errors.ts");
/// 传输层共享原语与帧队列。
pub const SHARED: &str = include_str!("../../../../assets/rpc-ts/client/src/shared.ts");
/// 浏览器 HTTP / SSE 传输。
pub const FETCH: &str = include_str!("../../../../assets/rpc-ts/client/src/fetch.ts");
/// Tauri 2 IPC 传输。
pub const TAURI: &str = include_str!("../../../../assets/rpc-ts/client/src/tauri.ts");
/// Web SSR 传输与脱水缓存。
pub const SSR: &str = include_str!("../../../../assets/rpc-ts/client/src/ssr.ts");
/// Capacitor 原生插件传输。
pub const CAPACITOR: &str = include_str!("../../../../assets/rpc-ts/client/src/capacitor.ts");
/// 自研 `kxed-webview` 双向 IPC 传输。
pub const WEBVIEW: &str = include_str!("../../../../assets/rpc-ts/client/src/webview.ts");
/// NSH QuickJS 传输。
pub const NSH: &str = include_str!("../../../../assets/rpc-ts/client/src/nsh.ts");
/// 子应用受限 `kxed_sub_rpc` 传输。
pub const SUBAPP: &str = include_str!("../../../../assets/rpc-ts/client/src/subapp.ts");
/// 客户端侧混合路由器。
pub const HYBRID: &str = include_str!("../../../../assets/rpc-ts/client/src/hybrid.ts");
/// WebSocket 传输共享类型、错误常量与收件箱。
pub(crate) const WS_SUPPORT: &str =
    include_str!("../../../../assets/rpc-ts/client/src/ws_support.ts");
/// WebSocket 订阅状态机与无 seq 流显式重订策略。
pub(crate) const WS_SUBSCRIPTION: &str =
    include_str!("../../../../assets/rpc-ts/client/src/ws_subscription.ts");
/// WebSocket 传输与自动选择。
pub const WS: &str = include_str!("../../../../assets/rpc-ts/client/src/ws.ts");

/// 全部运行时源文件按拓扑序合成一个自包含模块：去掉模块间相对 import 与再导出块。
pub(crate) fn runtime_source() -> String {
    let strip = |source: &str| -> String {
        let mut out = String::new();
        let mut in_reexports = false;
        for line in source.lines() {
            if line.trim() == "// kxed:reexports-begin" {
                in_reexports = true;
                continue;
            }
            if line.trim() == "// kxed:reexports-end" {
                in_reexports = false;
                continue;
            }
            if in_reexports || line.contains("from './") {
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    };
    [
        ERRORS,
        SHARED,
        FETCH,
        TAURI,
        SSR,
        CAPACITOR,
        WEBVIEW,
        NSH,
        SUBAPP,
        HYBRID,
        WS_SUPPORT,
        WS_SUBSCRIPTION,
        WS,
        RUNTIME,
    ]
    .into_iter()
    .map(strip)
    .collect::<Vec<_>>()
    .join("\n")
}

/// 运行时模块顶层声明的类型名（导出与否都算），命名类型不能与它们同名。
/// 生成物把命名类型写成 `export type X`，只与类型名冲突；函数和常量在值空间，内部辅助函数因此不占保留名。
pub(crate) fn runtime_exports() -> Vec<&'static str> {
    [
        ERRORS,
        SHARED,
        FETCH,
        TAURI,
        SSR,
        CAPACITOR,
        WEBVIEW,
        NSH,
        SUBAPP,
        HYBRID,
        WS_SUPPORT,
        WS_SUBSCRIPTION,
        WS,
        RUNTIME,
    ]
    .into_iter()
    .flat_map(str::lines)
    .filter(|line| !line.starts_with(char::is_whitespace))
    .filter_map(|line| {
        let mut words = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .split_whitespace();
        matches!(words.next(), Some("interface" | "type" | "class" | "enum"))
            .then(|| words.next())
            .flatten()
    })
    .map(|name| {
        name.split(['<', '(', ' ', ':', '=', '{'])
            .next()
            .unwrap_or(name)
    })
    .filter(|name| !name.is_empty())
    .collect()
}

#[derive(Command)]
#[command(
    name = "rpc ts",
    offline,
    about = "Generate the typed TypeScript client from ./app rpc describe output",
    long_about = "Usage: ./app rpc ts [--target web|tauri|capacitor|webview|nsh|desktop] [--int64 number|string] [--nsh-signals] [--check] <server.json|-> [local.json] <out.ts|->. Pass `-` for server to read from stdin or for out to write to stdout (not allowed with --check). Non-web targets also accept an optional local/host description document; pick or override the transport when creating the client: createRpc({ transport: fetchTransport(baseUrl) }), wsTransport(url), autoTransport(ws, http), ssrTransport(), tauriTransport(), capacitorTransport(), webviewTransport(), nshTransport(), subAppTransport() or hybridTransport(...). Pass --int64 string to map i64/u64 fields to TypeScript string instead of number. Pass --nsh-signals with --target nsh to emit createNshRpcQuery. With --check nothing is written and the command fails when the file differs from what the description produces."
)]
struct RpcTs {
    #[arg(
        long,
        value_name = "web|tauri|capacitor|webview|nsh|desktop",
        help = "Target client runtime; non-web targets also accept an optional local/host description"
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
        help = "Emit createNshRpcQuery signal hook helper (only allowed with --target nsh)"
    )]
    nsh_signals: bool,
    #[arg(
        long,
        help = "Compare with the existing file instead of writing it; fail when they differ"
    )]
    check: bool,
    #[arg(
        required,
        value_name = "FILE",
        help = "server.json (or `-` for stdin), optional local.json for non-web targets, then the output path (or `-` for stdout)"
    )]
    files: Vec<PathBuf>,
}

impl Command for RpcTs {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let target = self.target.unwrap_or_default();
        let int64 = self.int64.unwrap_or_default();
        let (inputs, out) = match (target.supports_local_describe(), self.files.as_slice()) {
            (false, [server, out]) => (vec![server], out),
            (true, [server, local, out]) => (vec![server, local], out),
            (true, [server, out]) => (vec![server], out),
            _ => {
                return Err(usage_error(
                    "expected <server.json|-> [local.json] <out.ts|->; local.json is not allowed with --target web",
                ))
            }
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
        let options = RpcTsOptions::new()
            .with_target(target)
            .with_int64(int64)
            .with_nsh_signals(self.nsh_signals);
        let source =
            generate_with(&documents[0], documents.get(1), options).map_err(usage_error)?;
        write_or_check(out, &source, self.check, "rpc ts")
    }
}

#[cfg(test)]
mod tests {
    use super::{generate, RpcTarget};
    use serde_json::{json, Value};

    fn returning(name: &str) -> Value {
        json!({
            "api_version": 1,
            "procedures": [{ "name": "probe", "kind": "query", "stream": false,
                "input": { "root": { "type": "null" }, "types": {} },
                "output": { "root": { "$ref": format!("#/components/schemas/{name}") }, "types": { name: { "type": "object" } } } }],
        })
    }

    #[test]
    fn internal_runtime_helpers_do_not_reserve_schema_type_names() {
        for name in [
            "Inbox",
            "FirstItemBudget",
            "SubscriptionRunner",
            "ResolvedUnsequencedPolicy",
        ] {
            let source = generate(&returning(name), None, RpcTarget::Web)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            assert!(source.contains(&format!("export type {name} = ")), "{name}");
        }
    }

    #[test]
    fn public_runtime_types_stay_reserved() {
        for name in ["RpcError", "Frame", "Reconnect", "WsSubscriptionStateEvent"] {
            let err = generate(&returning(name), None, RpcTarget::Web).unwrap_err();
            assert!(err.contains("clashes"), "{name}: {err}");
        }
    }
}

#[cfg(doctest)]
mod readme_examples {}

#[cfg(test)]
mod tests {
    use super::{generate, RpcTarget};
    use serde_json::{json, Value};

    fn document(kind: &str, stream: bool, retry: Option<bool>) -> Value {
        let unit = json!({"root":{"type":"null"}, "types":{}});
        let mut call = json!({
            "name":"orders.sync", "kind":kind, "stream":stream, "input":unit, "output":unit
        });
        if let Some(flag) = retry {
            call["idempotent"] = json!(flag);
        }
        json!({"api_version":1, "procedures":[call]})
    }

    #[test]
    fn desktop_merges_only_equivalent_retry_contracts() {
        let flags = [None, Some(false), Some(true)];
        for (kind, default) in [("query", true), ("mutation", false)] {
            for stream in [false, true] {
                for server in flags {
                    for local in flags {
                        let result = generate(
                            &document(kind, stream, server),
                            Some(&document(kind, stream, local)),
                            RpcTarget::Desktop,
                        );
                        let expected = server.unwrap_or(default);
                        if expected != local.unwrap_or(default) {
                            let Err(error) = result else {
                                panic!("冲突描述被合并 {kind} {server:?} {local:?}");
                            };
                            assert!(error.contains("orders.sync"), "{error}");
                            continue;
                        }
                        let source = result.unwrap();
                        let emitted: Vec<_> = source
                            .lines()
                            .map(str::trim)
                            .filter(|line| line.starts_with("\"orders.sync\": { kind:"))
                            .collect();
                        let row = format!(
                            "\"orders.sync\": {{ kind: '{kind}', stream: {stream}, idempotent: {expected} }},"
                        );
                        assert_eq!(emitted, [row], "{server:?} {local:?}");
                    }
                }
            }
        }
    }
}
