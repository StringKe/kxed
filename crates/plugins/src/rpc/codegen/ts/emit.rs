//! 拼出 kxed-rpc.ts：运行时源码原样在前，随后是 `API_VERSION`、命名类型、按名字分段的 `Rpc` 接口、kind 表与 `createRpc`。

use crate::rpc::codegen::ts::types::{jsdoc, type_of, RpcInt64Mode};
use kxed_runtime::procedure::description::{
    is_unit, DescribedProcedure as Procedure, ProcedureDescription as Model,
};
use serde_json::Value;
use std::collections::BTreeMap;

/// `./app rpc ts` 的代码生成选项。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpcTsOptions {
    pub target: RpcTarget,
    pub int64: RpcInt64Mode,
    pub nsh_signals: bool,
}

impl RpcTsOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_target(mut self, target: RpcTarget) -> Self {
        self.target = target;
        self
    }

    pub fn with_int64(mut self, int64: RpcInt64Mode) -> Self {
        self.int64 = int64;
        self
    }

    pub fn with_nsh_signals(mut self, enabled: bool) -> Self {
        self.nsh_signals = enabled;
        self
    }
}

/// 生成哪一端的客户端：`web` 只含服务端描述里的 procedure；其余客户端目标可再并入端侧本地描述。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RpcTarget {
    #[default]
    Web,
    /// `tauri` 的向后兼容别名。
    Desktop,
    Tauri,
    Capacitor,
    Webview,
    Nsh,
}

impl std::str::FromStr for RpcTarget {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "web" => Ok(Self::Web),
            "desktop" => Ok(Self::Desktop),
            "tauri" => Ok(Self::Tauri),
            "capacitor" => Ok(Self::Capacitor),
            "webview" => Ok(Self::Webview),
            "nsh" => Ok(Self::Nsh),
            other => Err(format!(
                "unknown target `{other}`; use web, tauri, capacitor, webview, nsh, or desktop"
            )),
        }
    }
}

impl RpcTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Desktop => "desktop",
            Self::Tauri => "tauri",
            Self::Capacitor => "capacitor",
            Self::Webview => "webview",
            Self::Nsh => "nsh",
        }
    }

    /// 是否允许并入第二份本地/宿主描述文件（除 `web` 外均支持）。
    pub fn supports_local_describe(self) -> bool {
        !matches!(self, Self::Web)
    }

    fn default_transport_expr(self) -> &'static str {
        match self {
            Self::Web => "(typeof (globalThis as { __kxed_ssr_call?: unknown }).__kxed_ssr_call === 'function' ? ssrTransport() : fetchTransport())",
            Self::Desktop | Self::Tauri => "tauriTransport()",
            Self::Capacitor => "capacitorTransport()",
            Self::Webview => "webviewTransport()",
            Self::Nsh => "nshTransport()",
        }
    }
}

/// `server` 是 `./app rpc describe` 的输出；`local` 是宿主/端侧本地 binary 的同一份输出（非 `web` 目标时可选传入）。
pub fn generate(
    server: &Value,
    local: Option<&Value>,
    target: RpcTarget,
) -> Result<String, String> {
    generate_with(server, local, RpcTsOptions::new().with_target(target))
}

/// 按给定 [`RpcTsOptions`] 生成 TypeScript 客户端源码，可切换 `i64`/`u64` 映射模式与 NSH 信号钩子。
pub fn generate_with(
    server: &Value,
    local: Option<&Value>,
    options: RpcTsOptions,
) -> Result<String, String> {
    let target = options.target;
    let int64 = options.int64;
    if options.nsh_signals && target != RpcTarget::Nsh {
        return Err("--nsh-signals only applies to --target nsh".to_owned());
    }
    let documents: Vec<&Value> = match (target.supports_local_describe(), local) {
        (false, None) => vec![server],
        (false, Some(_)) => {
            return Err("a local/desktop description does not apply to --target web".to_owned())
        }
        (true, local) => std::iter::once(server).chain(local).collect(),
    };
    let model = Model::read(&documents)?;
    let idempotent = crate::rpc::codegen::idempotent_by_name(&documents)?;
    let reserved = crate::rpc::codegen::ts::runtime_exports();
    let int64_banner = match int64 {
        RpcInt64Mode::Number => "",
        RpcInt64Mode::String => "，int64 string",
    };
    let nsh_banner = if options.nsh_signals {
        "，nsh signals"
    } else {
        ""
    };
    let mut out = format!("// 由 `./app rpc ts` 生成（api_version {}，target {}{int64_banner}{nsh_banner}），不要手改：描述变化后重新生成，`--check` 核对两者一致。\n", model.api_version, target.as_str());
    if options.nsh_signals {
        out.push_str("import { signal } from 'nsh'\n\n");
    }
    out.push_str(&crate::rpc::codegen::ts::runtime_source());
    out.push_str(&format!(
        "\nexport const API_VERSION = {}\n",
        model.api_version
    ));
    for (name, schema) in &model.types {
        if reserved.contains(&name.as_str())
            || matches!(
                name.as_str(),
                "Rpc" | "API_VERSION" | "PROCEDURES" | "CreateRpcOptions" | "NshRpcQueryState"
            )
        {
            return Err(format!("type `{name}` clashes with a name of the generated client; rename it with #[schema(as = ..)]"));
        }
        out.push('\n');
        if let Some(doc) = schema
            .get("description")
            .and_then(Value::as_str)
            .and_then(|text| jsdoc(text.trim(), ""))
        {
            out.push_str(&doc);
            out.push('\n');
        }
        out.push_str(&format!(
            "export type {name} = {}\n",
            type_of(schema, 0, int64)
        ));
    }
    let tree = routes(&model.procedures)?;
    out.push_str("\nexport interface Rpc ");
    out.push_str(&interface(&tree, &model.procedures, 0, int64));
    out.push_str("\n\nexport const PROCEDURES: Readonly<Record<string, ProcedureInfo>> = {\n");
    for procedure in &model.procedures {
        let is_idempotent = idempotent
            .get(&procedure.name)
            .copied()
            .unwrap_or(procedure.kind != kxed_runtime::procedure::ProcedureKind::Mutation);
        out.push_str(&format!(
            "  {}: {{ kind: '{}', stream: {}, idempotent: {} }},\n",
            Value::String(procedure.name.clone()),
            procedure.kind.as_str(),
            procedure.stream,
            is_idempotent
        ));
    }
    out.push_str("}\n\n");
    out.push_str("export type CreateRpcOptions = Omit<RpcOptions, 'transport'> & { transport?: Transport }\n\n");
    out.push_str("/** 带上生成时的 `API_VERSION`；服务端 `rpc.min_api_version` 高于它时调用返回 426 `rpc_upgrade_required`。 */\n");
    out.push_str(&format!(
        "export function createRpc(options: CreateRpcOptions = {{}}): Rpc {{\n  const transport = options.transport ?? {}\n  return createRpcClient<Rpc>({{ apiVersion: API_VERSION, ...options, transport }}, PROCEDURES)\n}}\n",
        target.default_transport_expr()
    ));
    if options.nsh_signals {
        out.push_str(
            r#"
export interface NshRpcQueryState<T> {
  data: () => T | undefined
  loading: () => boolean
  error: () => RpcError | Error | null
  refetch: () => Promise<T | undefined>
}

export function createNshRpcQuery<T>(fetcher: () => Promise<T>, initial?: { data: T }): NshRpcQueryState<T> {
  const data = signal<T | undefined>(initial?.data)
  const loading = signal<boolean>(false)
  const error = signal<RpcError | Error | null>(null)
  const refetch = async (): Promise<T | undefined> => {
    loading.set(true)
    error.set(null)
    try {
      const result = await fetcher()
      data.set(result)
      return result
    } catch (err) {
      error.set(err instanceof Error ? err : new Error(String(err)))
      return undefined
    } finally {
      loading.set(false)
    }
  }
  if (initial === undefined) void refetch()
  return {
    data: () => data(),
    loading: () => loading(),
    error: () => error(),
    refetch,
  }
}
"#,
        );
    }
    Ok(out)
}

#[derive(Default)]
struct Node {
    procedure: Option<usize>,
    children: BTreeMap<String, Node>,
}

fn routes(procedures: &[Procedure]) -> Result<Node, String> {
    let mut root = Node::default();
    for (index, procedure) in procedures.iter().enumerate() {
        let mut node = &mut root;
        for segment in procedure.name.split('.') {
            node = node
                .children
                .entry(camel(segment, &procedure.name)?)
                .or_default();
        }
        node.procedure = Some(index);
    }
    Ok(root)
}

/// `create_order` 写成 `createOrder`；运行时把它转回原名，转不回去的名字（大写、连续下划线、下划线后跟数字）报错。
fn camel(segment: &str, name: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut upper = false;
    for character in segment.chars() {
        if character == '_' {
            upper = true;
            continue;
        }
        out.push(if upper {
            character.to_ascii_uppercase()
        } else {
            character
        });
        upper = false;
    }
    let back: String = out
        .chars()
        .flat_map(|character| {
            if character.is_ascii_uppercase() {
                vec!['_', character.to_ascii_lowercase()]
            } else {
                vec![character]
            }
        })
        .collect();
    if back != segment || out.is_empty() {
        return Err(format!("procedure `{name}`: segment `{segment}` does not survive the camelCase round trip; use lowercase words joined by single underscores"));
    }
    Ok(out)
}

fn interface(node: &Node, procedures: &[Procedure], indent: usize, int64: RpcInt64Mode) -> String {
    let pad = "  ".repeat(indent + 1);
    let mut lines = vec!["{".to_owned()];
    if let Some(index) = node.procedure {
        lines.extend(method(&procedures[index], &pad, "", int64));
    }
    for (segment, child) in &node.children {
        if child.children.is_empty() {
            if let Some(index) = child.procedure {
                lines.extend(method(&procedures[index], &pad, segment, int64));
            }
            continue;
        }
        lines.push(format!(
            "{pad}{segment}: {}",
            interface(child, procedures, indent + 1, int64)
        ));
    }
    lines.push(format!("{}}}", "  ".repeat(indent)));
    lines.join("\n")
}

/// `segment` 为空表示调用签名：同一个名字既是 procedure 又是下一级的前缀。
fn method(procedure: &Procedure, pad: &str, segment: &str, int64: RpcInt64Mode) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(doc) = jsdoc(procedure.description.trim(), pad) {
        lines.push(doc);
    }
    let input = if is_unit(&procedure.input) {
        "input?: null".to_owned()
    } else {
        format!("input: {}", type_of(&procedure.input, pad.len() / 2, int64))
    };
    let output = type_of(&procedure.output, pad.len() / 2, int64);
    let result = if procedure.stream {
        format!("AsyncIterable<{output}>")
    } else {
        format!("Promise<{output}>")
    };
    lines.push(format!(
        "{pad}{segment}({input}, options?: CallOptions): {result}"
    ));
    lines
}
