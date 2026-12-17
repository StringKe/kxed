use cedar_policy::EntityTypeName;
use kxed_core::auth::{AttrType, ColumnMapping};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// 从 Cedar JSON Schema 提取的实体投影表：用于将共享 `EntityStore` 闭包安全投影到当前服务的 Schema 边界，
/// 并为内存目录批量授权自动推导未显式声明的标量与实体引用列映射。
#[derive(Clone, Debug, Default)]
pub(crate) struct EntitySchemaProjection {
    entities: HashMap<EntityTypeName, EntityTypeSpec>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EntityTypeSpec {
    pub(crate) allowed_parents: HashSet<EntityTypeName>,
    pub(crate) declared_attrs: HashSet<String>,
    pub(crate) attr_types: HashMap<String, (AttrType, bool)>,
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
                        let resolved = resolve_ns(ns, parent, entity_types);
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
                    for (attr_name, attr_val) in attrs {
                        spec.declared_attrs.insert(attr_name.clone());
                        if let Some((ty, nullable)) = parse_attr_type(ns, attr_val, entity_types) {
                            spec.attr_types.insert(attr_name.clone(), (ty, nullable));
                        }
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

    /// 为内存目录批量授权补齐尚未出现在 `explicit` 中的同名 `ColumnMapping`。
    pub(crate) fn merge_column_mappings(
        &self,
        resource_type: &str,
        explicit: &[ColumnMapping],
    ) -> Vec<ColumnMapping> {
        let mut merged = explicit.to_vec();
        let Ok(type_name) = EntityTypeName::from_str(resource_type) else {
            return merged;
        };
        let Some(spec) = self.entities.get(&type_name) else {
            return merged;
        };
        let existing: HashSet<&str> = explicit.iter().map(|m| m.attr_name.as_ref()).collect();
        for (attr_name, (attr_type, nullable)) in &spec.attr_types {
            if !existing.contains(attr_name.as_str()) {
                merged.push(ColumnMapping {
                    attr_name: Cow::Owned(attr_name.clone()),
                    column_name: Cow::Owned(attr_name.clone()),
                    attr_type: attr_type.clone(),
                    nullable: *nullable,
                });
            }
        }
        merged
    }
}

fn resolve_ns(ns: &str, name: &str, entity_types: &serde_json::Map<String, Value>) -> String {
    if name.contains("::") || ns.is_empty() {
        name.to_owned()
    } else if entity_types.contains_key(name) {
        format!("{ns}::{name}")
    } else {
        name.to_owned()
    }
}

fn parse_attr_type(
    ns: &str,
    val: &Value,
    entity_types: &serde_json::Map<String, Value>,
) -> Option<(AttrType, bool)> {
    let obj = val.as_object()?;
    let nullable = !obj.get("required").and_then(Value::as_bool).unwrap_or(true);
    let ty = match obj.get("type").and_then(Value::as_str)? {
        "Boolean" => AttrType::Bool,
        "Long" => AttrType::Long,
        "String" => AttrType::String,
        "Entity" => {
            let name = obj.get("name").and_then(Value::as_str)?;
            AttrType::Entity(resolve_ns(ns, name, entity_types))
        }
        _ => return None,
    };
    Some((ty, nullable))
}
