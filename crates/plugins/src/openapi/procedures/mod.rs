//! 把每个对外 procedure 投影进 OpenAPI 3.1：同时生成 `POST /_rpc/{name}` 与可选的语义化 REST 路径
//! （`get`、`post`、`put`、`patch`、`delete`）；值调用的 output 是 200（或自定义 2xx）JSON，流式 output 是 `text/event-stream`。

mod rest;

use kxed_runtime::procedure::{
    public_list, schema, ProcedureDescriptor, ProcedureKind, CONFIRMATION_HEADER, RPC_PREFIX,
};
use rest::rest_operation;
use serde_json::{json, Map, Value};

/// 投影进文档的 procedure 个数；schema 规范化失败时返回 procedure 名与原因。
pub(crate) fn project(document: &mut Value) -> Result<usize, String> {
    let listed = public_list();
    let schemes: Vec<String> = document["components"]["securitySchemes"]
        .as_object()
        .map(|schemes| schemes.keys().cloned().collect())
        .unwrap_or_default();
    let mut paths: Map<String, Value> = Map::new();
    let mut types = Map::new();
    for descriptor in &listed {
        let input = normalized(descriptor, "input", descriptor.input, &mut types)?;
        let output = normalized(descriptor, "output", descriptor.output, &mut types)?;
        insert_operation(
            &mut paths,
            format!("{RPC_PREFIX}/{}", descriptor.name),
            "post",
            rpc_operation(descriptor, input.clone(), output.clone(), &schemes),
        );
        if let Some(route) = descriptor.http {
            let rest = rest_operation(descriptor, route, input, output, &types, &schemes);
            insert_operation(
                &mut paths,
                route.path.to_owned(),
                route.method.as_openapi_key(),
                rest,
            );
        }
    }
    let Some(root) = document.as_object_mut() else {
        return Err("the document is not a JSON object".to_owned());
    };
    let path_map = root.entry("paths").or_insert_with(|| json!({}));
    if let Some(existing) = path_map.as_object_mut() {
        for (path, methods) in paths {
            match (existing.get_mut(&path), methods) {
                (Some(Value::Object(target)), Value::Object(added)) => target.extend(added),
                (_, added) => {
                    existing.insert(path, added);
                }
            }
        }
    }
    let components = root.entry("components").or_insert_with(|| json!({}));
    if let Some(schemas) = components
        .as_object_mut()
        .map(|components| components.entry("schemas").or_insert_with(|| json!({})))
        .and_then(Value::as_object_mut)
    {
        for (name, schema) in types {
            schemas.entry(name).or_insert(schema);
        }
    }
    Ok(listed.len())
}

fn insert_operation(paths: &mut Map<String, Value>, path: String, method: &str, op: Value) {
    let entry = paths.entry(path).or_insert_with(|| json!({}));
    if let Some(methods) = entry.as_object_mut() {
        methods.insert(method.to_owned(), op);
    }
}

/// `()` 规范化成 `type: "null"`：没有 input 时不写请求体，没有返回值时 200 的响应体是 `null`。
fn normalized(
    descriptor: &ProcedureDescriptor,
    side: &str,
    source: fn() -> Value,
    types: &mut Map<String, Value>,
) -> Result<Option<Value>, String> {
    let set = schema::normalize(&source())
        .map_err(|reason| format!("procedure `{}`: {side} schema {reason}", descriptor.name))?;
    types.extend(set.types);
    Ok((set.root.get("type").and_then(Value::as_str) != Some("null")).then_some(set.root))
}

fn rpc_operation(
    descriptor: &ProcedureDescriptor,
    input: Option<Value>,
    output: Option<Value>,
    schemes: &[String],
) -> Value {
    let mut operation = base_operation(
        descriptor,
        descriptor.name.to_owned(),
        "procedure",
        200,
        input.is_some(),
        output,
        schemes,
    );
    if let Some(schema) = input {
        operation["requestBody"] =
            json!({ "required": true, "content": { "application/json": { "schema": schema } } });
    }
    operation
}

pub(super) fn base_operation(
    descriptor: &ProcedureDescriptor,
    operation_id: String,
    tag: &str,
    success_status: u16,
    has_input: bool,
    output: Option<Value>,
    schemes: &[String],
) -> Value {
    let error = json!({ "content": { "application/json": { "schema": { "$ref": "#/components/schemas/AppErr" } } } });
    let success = match (descriptor.stream, success_status, output) {
        (true, _, item) => json!({
            "description": "SSE 帧流：`item` 帧带一个元素，`error` 帧带一次失败的 `AppErr`，`done` 帧结束",
            "content": { "text/event-stream": { "schema": { "type": "string" }, "x-kxed-stream": item.unwrap_or(json!({ "type": "null" })) } },
        }),
        (false, 204, None) => json!({ "description": "执行成功，无响应体" }),
        (false, _, Some(schema)) => json!({
            "description": "调用结果",
            "content": { "application/json": { "schema": schema } },
        }),
        (false, _, None) => json!({
            "description": "没有返回值，响应体是 `null`",
            "content": { "application/json": { "schema": { "type": "null" } } },
        }),
    };
    let mut responses = Map::new();
    responses.insert(success_status.to_string(), success);
    let mut failure = |status: &str, description: &str| {
        let mut response = error.clone();
        response["description"] = Value::String(description.to_owned());
        responses.insert(status.to_owned(), response);
    };
    if has_input {
        failure(
            "422",
            "input 校验失败：`fields` 按字段给出消息，`violations` 给出规则与参数",
        );
    }
    if !descriptor.public {
        failure("401", "没有登录或凭据已失效");
    }
    if !descriptor.access.roles.is_empty()
        || !descriptor.access.permissions.is_empty()
        || !descriptor.access.can.is_empty()
    {
        failure(
            "403",
            "当前身份缺少执行该操作所需的角色、权限或对象级 Policy 授权",
        );
    }
    if descriptor.bind {
        failure("404", "目标记录不存在，或当前身份无权查看该记录");
    }
    if descriptor
        .layers
        .iter()
        .any(|layer| layer.name == "rate_limit")
    {
        failure("429", "超出限流配额，见 `Retry-After` 响应头");
    }
    for code in descriptor.errors {
        let status = code.status.to_string();
        let line = format!("`{}`：{}", code.code, code.description);
        match responses.get_mut(&status) {
            Some(existing) => {
                let merged = format!(
                    "{}；{line}",
                    existing["description"].as_str().unwrap_or_default()
                );
                existing["description"] = Value::String(merged);
            }
            None => {
                let mut response = error.clone();
                response["description"] = Value::String(line);
                responses.insert(status, response);
            }
        }
    }
    let mut default_err = error;
    default_err["description"] = Value::String("调用失败，`error` 是错误码".to_owned());
    responses.insert("default".to_owned(), default_err);
    let mut headers = vec![json!({
        "name": "X-Kxed-Api",
        "in": "header",
        "required": false,
        "description": "客户端的 API 世代；低于 `rpc.min_api_version` 时返回 426 `rpc_upgrade_required`",
        "schema": { "type": "integer", "minimum": 1 },
    })];
    if descriptor.kind == ProcedureKind::Mutation {
        headers.push(json!({
            "name": "Idempotency-Key",
            "in": "header",
            "required": false,
            "description": "客户端幂等键；重复提交携带相同键时避免重复产生副作用",
            "schema": { "type": "string", "minLength": 1, "maxLength": 128 },
        }));
    }
    if descriptor.recent_auth.is_some() {
        headers.push(json!({
            "name": CONFIRMATION_HEADER,
            "in": "header",
            "required": false,
            "description": "近期重新认证的确认令牌（Bearer 调用满足 `recent_auth` 时携带）",
            "schema": { "type": "string" },
        }));
    }
    let mut operation = json!({
        "x-kxed-idempotent": descriptor.idempotent,
        "operationId": operation_id,
        "summary": descriptor.name,
        "tags": [tag],
        "parameters": headers,
        "responses": responses,
    });
    let description = descriptor.description.trim();
    if !description.is_empty() {
        operation["description"] = Value::String(description.to_owned());
    }
    if descriptor.public {
        operation["security"] = json!([]);
    } else if !schemes.is_empty() {
        operation["security"] =
            Value::Array(schemes.iter().map(|scheme| json!({ scheme: [] })).collect());
    }
    operation
}
