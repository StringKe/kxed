//! 拼出一个 Java 源文件：一个 `final class`，嵌套全部类型、传输层与每个 procedure 一个方法。

use crate::rpc_java::names::{javadoc, member, pascal};
use crate::rpc_java::types::Types;
use kxed_runtime::procedure::description::{is_unit, DescribedProcedure, ProcedureDescription};
use serde_json::Value;
use std::collections::BTreeMap;

const RUNTIME: &str = include_str!("runtime.java");

const IMPORTS: &[&str] = &[
    "com.fasterxml.jackson.annotation.JsonInclude",
    "com.fasterxml.jackson.annotation.JsonProperty",
    "com.fasterxml.jackson.annotation.JsonSubTypes",
    "com.fasterxml.jackson.annotation.JsonTypeInfo",
    "java.io.BufferedReader",
    "java.io.IOException",
    "java.io.InputStream",
    "java.io.InputStreamReader",
    "java.net.URI",
    "java.net.http.HttpClient",
    "java.net.http.HttpRequest",
    "java.net.http.HttpResponse",
    "java.nio.charset.StandardCharsets",
    "java.util.ArrayList",
    "java.util.LinkedHashMap",
    "java.util.List",
    "java.util.Map",
    "java.util.concurrent.Flow",
    "java.util.function.Supplier",
    "tools.jackson.core.JacksonException",
    "tools.jackson.core.type.TypeReference",
    "tools.jackson.databind.JsonNode",
    "tools.jackson.databind.json.JsonMapper",
];

/// `package` 为空时不写 package 声明；`class` 是文件名去掉 `.java`。
pub fn generate(server: &Value, package: Option<&str>, class: &str) -> Result<String, String> {
    if !is_identifier(class) {
        return Err(format!(
            "`{class}` is not a Java class name; name the output file like KxedRpc.java"
        ));
    }
    if let Some(package) = package.filter(|package| !package.split('.').all(is_identifier)) {
        return Err(format!("`{package}` is not a Java package name"));
    }
    let description = ProcedureDescription::read(&[server])?;
    let mut types = Types::new(&description.types);
    if description.types.contains_key(class) {
        return Err(format!("type `{class}` has the same name as the client class; name the output file differently"));
    }
    types.declare_named()?;
    let methods = methods(&description.procedures, &mut types)?;
    let mut out = format!("// 由 `./app rpc java` 生成（api_version {}），不要手改：描述变化后重新生成，`--check` 核对两者一致。\n", description.api_version);
    if let Some(package) = package {
        out.push_str(&format!("package {package};\n"));
    }
    out.push('\n');
    for import in IMPORTS {
        out.push_str(&format!("import {import};\n"));
    }
    out.push_str(&format!("\n/** kxed procedure 客户端：每个对外 procedure 一个方法，值调用同步返回，流式返回 {{@link Flow.Publisher}}。 */\npublic final class {class} {{\n"));
    out.push_str(&format!(
        "    public static final int API_VERSION = {};\n\n",
        description.api_version
    ));
    out.push_str(&RUNTIME.replace("KxedRpc", class));
    for declaration in types.declarations.values() {
        out.push('\n');
        out.push_str(declaration);
    }
    for method in methods {
        out.push('\n');
        out.push_str(&method);
    }
    out.push_str("}\n");
    Ok(out)
}

fn methods(
    procedures: &[DescribedProcedure],
    types: &mut Types<'_>,
) -> Result<Vec<String>, String> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    let mut out = Vec::new();
    for procedure in procedures {
        let method = member(&procedure.name);
        if let Some(other) = seen.insert(method.clone(), &procedure.name) {
            return Err(format!("procedures `{other}` and `{}` both become the Java method `{method}`; rename one of them", procedure.name));
        }
        let base = pascal(&procedure.name);
        let parameter = if is_unit(&procedure.input) {
            None
        } else {
            Some(types.java_type(&procedure.input, &format!("{base}Input"), false)?)
        };
        let unit_output = is_unit(&procedure.output);
        let element = if unit_output {
            "JsonNode".to_owned()
        } else {
            types.java_type(
                &procedure.output,
                &format!("{base}{}", if procedure.stream { "Item" } else { "Output" }),
                true,
            )?
        };
        let name = Value::String(procedure.name.clone());
        let (signature, argument) = match &parameter {
            Some(ty) => (format!("{ty} input"), "input"),
            None => (String::new(), "null"),
        };
        let mut text = javadoc(&procedure.description, "    ");
        if procedure.stream {
            text.push_str(&format!("    public Flow.Publisher<{element}> {method}({signature}) {{\n        return stream({name}, {argument}, new TypeReference<{element}>() {{}});\n    }}\n"));
        } else if unit_output {
            text.push_str(&format!("    public void {method}({signature}) {{\n        call({name}, {argument}, new TypeReference<JsonNode>() {{}});\n    }}\n"));
        } else {
            text.push_str(&format!("    public {element} {method}({signature}) {{\n        return call({name}, {argument}, new TypeReference<{element}>() {{}});\n    }}\n"));
        }
        out.push(text);
    }
    Ok(out)
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
}
