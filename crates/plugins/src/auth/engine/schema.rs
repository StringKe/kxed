//! `kxed_core::auth::SchemaRegistry` 到 `cedar_policy::Schema` 的合成器。
//! 合并实体、资源、动作并自动注入内置类型与标准 `AuthContext` 字段。

use cedar_policy::{EntityTypeName, Schema};
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AuthzError, EntityTypeSchema, SchemaRegistry,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::str::FromStr;

/// 从 Cedar JSON Schema 提取的实体投影表：用于将共享 `EntityStore` 中的闭包安全投影到当前服务的 Schema 边界内。
#[derive(Clone, Debug, Default)]
pub(crate) struct EntitySchemaProjection {
    entities: HashMap<EntityTypeName, EntityTypeSpec>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EntityTypeSpec {
    pub(crate) allowed_parents: HashSet<EntityTypeName>,
    pub(crate) declared_attrs: HashSet<String>,
}

impl EntitySchemaProjection {
    pub(crate) fn from_schema_json(root: &Value) -> Self {
        let mut entities = HashMap::new();
        let Some(namespaces) = root.as_object() else {
            return Self { entities };
        };
        for (ns, ns_val) in namespaces {
            let Some(entity_types) = ns_val.get("entityTypes").and_then(Value::as_object) else {
                continue;
            };
            for (short_name, entity_val) in entity_types {
                let full_name = if ns.is_empty() {
                    short_name.clone()
                } else {
                    format!("{ns}::{short_name}")
                };
                let Ok(type_name) = EntityTypeName::from_str(&full_name) else {
                    continue;
                };
                let mut spec = EntityTypeSpec::default();
                if let Some(parents) = entity_val.get("memberOfTypes").and_then(Value::as_array) {
                    for parent in parents.iter().filter_map(Value::as_str) {
                        let resolved = if parent.contains("::") || ns.is_empty() {
                            parent.to_owned()
                        } else if entity_types.contains_key(parent) {
                            format!("{ns}::{parent}")
                        } else {
                            parent.to_owned()
                        };
                        if let Ok(parent_ty) = EntityTypeName::from_str(&resolved) {
                            spec.allowed_parents.insert(parent_ty);
                        }
                    }
                }
                if let Some(attrs) = entity_val
                    .get("shape")
                    .and_then(|shape| shape.get("attributes"))
                    .and_then(Value::as_object)
                {
                    for attr_name in attrs.keys() {
                        spec.declared_attrs.insert(attr_name.clone());
                    }
                }
                entities.insert(type_name, spec);
            }
        }
        Self { entities }
    }

    pub(crate) fn get(&self, ty: &EntityTypeName) -> Option<&EntityTypeSpec> {
        self.entities.get(ty)
    }

    pub(crate) fn contains_type(&self, ty: &EntityTypeName) -> bool {
        self.entities.contains_key(ty)
    }
}

/// 构造 Cedar JSON Schema 所需的命名空间与标准上下文定义。
pub fn build_cedar_schema(registry: &SchemaRegistry) -> Result<Schema, AuthzError> {
    let json = build_cedar_schema_json(registry);
    Schema::from_json_value(json)
        .map_err(|err| AuthzError::Schema(format!("failed to compile Cedar schema: {err}")))
}

type NamespaceSchema = (Map<String, Value>, Map<String, Value>);

/// 导出标准 Cedar JSON Schema（供调试、权限矩阵导出与启动期编译共用）。
pub fn build_cedar_schema_json(registry: &SchemaRegistry) -> Value {
    let mut namespaces: BTreeMap<String, NamespaceSchema> = BTreeMap::new();

    // 1. 收集已注册实体类型，按 namespace 分组。
    let mut principal_types: BTreeSet<String> = BTreeSet::new();
    let mut resource_types: BTreeSet<String> = BTreeSet::new();
    let mut all_entity_names: BTreeSet<String> = BTreeSet::new();

    for entity in registry.entities() {
        all_entity_names.insert(entity.name.clone());
        let (ns, short_name) = split_namespace(&entity.name);
        let entry = namespaces.entry(ns.to_owned()).or_default();
        entry
            .0
            .insert(short_name.to_owned(), entity_to_cedar_json(entity));

        if entity.table.is_some() || !entity.columns.is_empty() {
            resource_types.insert(entity.name.clone());
        } else {
            principal_types.insert(entity.name.clone());
        }
    }

    // 2. 自动补齐内置实体类型：Group（允许嵌套 Group/Role）、Role（允许继承 Role）、System、Resource（兜底空资源类型）。
    for (builtin, default_def) in [
        ("Group", json!({ "memberOfTypes": ["Group", "Role"] })),
        ("Role", json!({ "memberOfTypes": ["Role"] })),
        ("System", json!({})),
        ("Resource", json!({})),
        ("Debug", json!({})),
    ] {
        if !all_entity_names.contains(builtin) {
            let entry = namespaces.entry(String::new()).or_default();
            entry.0.insert(builtin.to_owned(), default_def);
            all_entity_names.insert(builtin.to_owned());
        }
    }
    principal_types.insert("System".to_owned());
    resource_types.insert("Resource".to_owned());
    resource_types.insert("Debug".to_owned());

    // 过滤掉 Group / Role 作为直接 principal 的默认集合，保留显式主体与 System。
    let effective_principals: Vec<String> = principal_types
        .iter()
        .filter(|name| name.as_str() != "Group" && name.as_str() != "Role")
        .cloned()
        .collect();
    let effective_resources: Vec<String> = resource_types.iter().cloned().collect();

    // 3. 推断 `context.on_behalf_of` 的 Cedar 实体类型并生成标准 AuthContext 记录形状。
    let on_behalf_of_type = resolve_on_behalf_of_type(registry, &effective_principals);
    let standard_context = standard_auth_context_json(&on_behalf_of_type);

    // 4. 注册业务动作。
    for action in registry.actions() {
        let ns = action.namespace.clone();
        let entry = namespaces.entry(ns).or_default();
        let p_types = if action.principal_types.is_empty() {
            effective_principals.clone()
        } else {
            action.principal_types.clone()
        };
        let r_types = if action.resource_types.is_empty() {
            effective_resources.clone()
        } else {
            action.resource_types.clone()
        };
        entry.1.insert(
            action.name.clone(),
            action_to_cedar_json(action, &p_types, &r_types, &standard_context),
        );
    }

    // 5. 确保内置账户与运维动作在对应命名空间中存在，使内置 forbid 护栏与 Fly 后台页面能通过 Strict 校验。
    let impersonate_resources: Vec<String> = effective_resources
        .iter()
        .chain(effective_principals.iter())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    for (ns, actions) in [
        (
            "Auth",
            &[
                "ChangePassword",
                "ManageTwoFactor",
                "DeleteAccount",
                "Impersonate",
            ][..],
        ),
        (
            "Account",
            &["ManageUsers", "ManageMembers", "ManageTenants"][..],
        ),
        (
            "Ops",
            &["ManageOps", "ManageQueues", "ManageDeadLetters"][..],
        ),
        ("Debug", &["Inspect"][..]),
    ] {
        let entry = namespaces.entry(ns.to_owned()).or_default();
        for builtin_action in actions {
            let resource_types = if ns == "Auth" && *builtin_action == "Impersonate" {
                &impersonate_resources
            } else {
                &effective_resources
            };
            entry
                .1
                .entry((*builtin_action).to_owned())
                .or_insert_with(|| {
                    json!({
                        "appliesTo": {
                            "principalTypes": effective_principals,
                            "resourceTypes": resource_types,
                            "context": standard_context,
                        }
                    })
                });
        }
    }

    let mut root = Map::new();
    for (ns, (entity_types, actions)) in namespaces {
        root.insert(
            ns,
            json!({
                "entityTypes": Value::Object(entity_types),
                "actions": Value::Object(actions),
            }),
        );
    }
    Value::Object(root)
}

fn split_namespace(full: &str) -> (&str, &str) {
    match full.rsplit_once("::") {
        Some((ns, name)) => (ns, name),
        None => ("", full),
    }
}

fn attr_type_to_cedar_json(ty: &AttrType) -> Value {
    match ty {
        AttrType::Bool => json!({ "type": "Boolean" }),
        AttrType::Long => json!({ "type": "Long" }),
        AttrType::String => json!({ "type": "String" }),
        AttrType::Entity(name) => json!({ "type": "Entity", "name": name }),
        AttrType::Set(elem) => json!({
            "type": "Set",
            "element": attr_type_to_cedar_json(elem),
        }),
        AttrType::Record(fields) => record_attrs_to_cedar_json(fields),
    }
}

fn attr_schema_to_cedar_json(schema: &AttrSchema) -> Value {
    let mut obj = match attr_type_to_cedar_json(&schema.attr_type) {
        Value::Object(map) => map,
        _ => unreachable!("attr_type_to_cedar_json always returns object"),
    };
    obj.insert("required".to_owned(), Value::Bool(schema.required));
    Value::Object(obj)
}

fn record_attrs_to_cedar_json(attrs: &BTreeMap<String, AttrSchema>) -> Value {
    let mut map = Map::new();
    for (name, schema) in attrs {
        map.insert(name.clone(), attr_schema_to_cedar_json(schema));
    }
    json!({
        "type": "Record",
        "attributes": Value::Object(map),
    })
}

fn entity_to_cedar_json(entity: &EntityTypeSchema) -> Value {
    let mut obj = Map::new();
    if !entity.member_of.is_empty() {
        obj.insert("memberOfTypes".to_owned(), json!(entity.member_of));
    }
    if !entity.attrs.is_empty() {
        obj.insert(
            "shape".to_owned(),
            record_attrs_to_cedar_json(&entity.attrs),
        );
    }
    Value::Object(obj)
}

fn action_to_cedar_json(
    _action: &ActionSchema,
    principal_types: &[String],
    resource_types: &[String],
    standard_context: &Value,
) -> Value {
    json!({
        "appliesTo": {
            "principalTypes": principal_types,
            "resourceTypes": resource_types,
            "context": standard_context,
        }
    })
}

/// 生成标准 `AuthContext` 的 Cedar Record Schema。
/// 包含引擎必填上下文与按需注入的可选字段（如 `tenant`、`recent_auth`、`on_behalf_of`）。
fn standard_auth_context_json(on_behalf_of_type: &str) -> Value {
    json!({
        "type": "Record",
        "attributes": {
            "action_id": { "type": "String", "required": true },
            "is_restricted_token": { "type": "Boolean", "required": true },
            "token_abilities": {
                "type": "Set",
                "element": { "type": "String" },
                "required": true
            },
            "is_cookie_session": { "type": "Boolean", "required": true },
            "tenant": { "type": "String", "required": false },
            "recent_auth": {
                "type": "Record",
                "required": false,
                "attributes": {
                    "verified": { "type": "Boolean", "required": true },
                    "age_secs": { "type": "Long", "required": true },
                    "factor": { "type": "String", "required": true }
                }
            },
            "impersonator": { "type": "String", "required": false },
            "on_behalf_of": { "type": "Entity", "name": on_behalf_of_type, "required": false },
            "auth_scheme": { "type": "String", "required": false },
            "client_ip": { "type": "String", "required": false },
            "credential_id": { "type": "String", "required": false },
            "request_id": { "type": "String", "required": false },
            "system_call_reason": { "type": "String", "required": false }
        }
    })
}

fn resolve_on_behalf_of_type(registry: &SchemaRegistry, effective_principals: &[String]) -> String {
    if let Some(explicit) = registry.on_behalf_of_type() {
        return explicit.to_owned();
    }
    for preferred in ["Employee", "User", "AdminUser"] {
        if effective_principals.iter().any(|p| p == preferred) {
            return preferred.to_owned();
        }
    }
    if let Some(first_human) = effective_principals
        .iter()
        .find(|p| !matches!(p.as_str(), "System" | "Service" | "ServicePrincipal"))
    {
        return first_human.clone();
    }
    "System".to_owned()
}
