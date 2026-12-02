//! 拼出 kxed-rpc.ts：运行时源码原样在前，随后是 `API_VERSION`、命名类型、按名字分段的 `Rpc` 接口、kind 表与 `createRpc`。

use crate::rpc_ts::types::{jsdoc, type_of, RpcInt64Mode};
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
}

/// 生成哪一端的客户端：`web` 只含服务端描述里的 procedure，`desktop` 再并入只在桌面存在的那些。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RpcTarget {
    #[default]
    Web,
    Desktop,
}

impl std::str::FromStr for RpcTarget {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "web" => Ok(Self::Web),
            "desktop" => Ok(Self::Desktop),
            other => Err(format!("unknown target `{other}`; use web or desktop")),
        }
    }
}

impl RpcTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Desktop => "desktop",
        }
    }
}

/// `server` 是 `./app rpc describe` 的输出；`desktop` 是桌面 binary 的同一份输出，只在 `RpcTarget::Desktop` 时读。
pub fn generate(
    server: &Value,
    desktop: Option<&Value>,
    target: RpcTarget,
) -> Result<String, String> {
    generate_with(server, desktop, RpcTsOptions::new().with_target(target))
}

/// 按给定 [`RpcTsOptions`] 生成 TypeScript 客户端源码，可切换 `i64`/`u64` 映射模式。
pub fn generate_with(
    server: &Value,
    desktop: Option<&Value>,
    options: RpcTsOptions,
) -> Result<String, String> {
    let target = options.target;
    let int64 = options.int64;
    let documents: Vec<&Value> = match (target, desktop) {
        (RpcTarget::Web, None) => vec![server],
        (RpcTarget::Web, Some(_)) => {
            return Err("a desktop description only applies to --target desktop".to_owned())
        }
        (RpcTarget::Desktop, desktop) => std::iter::once(server).chain(desktop).collect(),
    };
    let model = Model::read(&documents)?;
    let idempotent = idempotent_by_name(&documents)?;
    let reserved = runtime_exports();
    let int64_banner = match int64 {
        RpcInt64Mode::Number => "",
        RpcInt64Mode::String => "，int64 string",
    };
    let mut out = format!("// 由 `./app rpc ts` 生成（api_version {}，target {}{int64_banner}），不要手改：描述变化后重新生成，`--check` 核对两者一致。\n", model.api_version, target.as_str());
    out.push_str(&crate::rpc_ts::runtime_source());
    out.push_str(&format!(
        "\nexport const API_VERSION = {}\n",
        model.api_version
    ));
    for (name, schema) in &model.types {
        if reserved.contains(&name.as_str())
            || name == "Rpc"
            || name == "API_VERSION"
            || name == "PROCEDURES"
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
    out.push_str("/** 带上生成时的 `API_VERSION`；服务端 `rpc.min_api_version` 高于它时调用返回 426 `rpc_upgrade_required`。 */\n");
    out.push_str("export function createRpc(options: RpcOptions): Rpc {\n  return createRpcClient<Rpc>({ apiVersion: API_VERSION, ...options }, PROCEDURES)\n}\n");
    Ok(out)
}

/// 运行时导出的名字，命名类型不能与它们同名。
fn runtime_exports() -> Vec<&'static str> {
    crate::rpc_ts::ERRORS
        .lines()
        .chain(crate::rpc_ts::RUNTIME.lines())
        .filter_map(|line| line.strip_prefix("export "))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .map(|name| name.split(['<', '(', ' ', ':', '=']).next().unwrap_or(name))
        .collect()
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

fn idempotent_by_name(documents: &[&Value]) -> Result<BTreeMap<String, bool>, String> {
    let mut map = BTreeMap::new();
    for document in documents {
        let Some(listed) = document.get("procedures").and_then(Value::as_array) else {
            continue;
        };
        for entry in listed {
            let Some(name) = entry.get("name").and_then(Value::as_str) else {
                continue;
            };
            let default_idempotent = entry.get("kind").and_then(Value::as_str) != Some("mutation");
            let idempotent = entry
                .get("idempotent")
                .and_then(Value::as_bool)
                .unwrap_or(default_idempotent);
            if let Some(&existing) = map.get(name) {
                if existing != idempotent {
                    return Err(format!(
                        "procedure `{name}` is described differently in the two files"
                    ));
                }
            } else {
                map.insert(name.to_owned(), idempotent);
            }
        }
    }
    Ok(map)
}
