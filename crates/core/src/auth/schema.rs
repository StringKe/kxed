use super::{AccessPrincipal, AccessResource, ActionMeta, ActionSet, AuthzError, ColumnMapping};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Schema 中间表示的属性类型（不依赖 `cedar-policy`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttrType {
    Bool,
    Long,
    String,
    Entity(String),
    Set(Box<AttrType>),
    Record(BTreeMap<String, AttrSchema>),
}

/// 单个实体属性的 Schema 定义。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttrSchema {
    pub attr_type: AttrType,
    pub required: bool,
}

impl AttrSchema {
    pub fn required(attr_type: AttrType) -> Self {
        Self {
            attr_type,
            required: true,
        }
    }

    pub fn optional(attr_type: AttrType) -> Self {
        Self {
            attr_type,
            required: false,
        }
    }
}

/// 实体类型的 Schema 中间表示（涵盖主体、组、角色与资源）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityTypeSchema {
    pub name: String,
    pub member_of: Vec<String>,
    pub attrs: BTreeMap<String, AttrSchema>,
    pub table: Option<String>,
    pub columns: Vec<ColumnMapping>,
}

impl EntityTypeSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            member_of: Vec::new(),
            attrs: BTreeMap::new(),
            table: None,
            columns: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_member_of<I, S>(mut self, parents: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.member_of.extend(parents.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn with_attr(mut self, name: impl Into<String>, schema: AttrSchema) -> Self {
        self.attrs.insert(name.into(), schema);
        self
    }

    #[must_use]
    pub fn with_table(mut self, table: impl Into<String>) -> Self {
        self.table = Some(table.into());
        self
    }

    #[must_use]
    pub fn with_column_mapping(mut self, mapping: ColumnMapping) -> Self {
        let attr_schema = AttrSchema {
            attr_type: mapping.attr_type.clone(),
            required: !mapping.nullable,
        };
        self.attrs
            .insert(mapping.attr_name.to_string(), attr_schema);
        self.columns.push(mapping);
        self
    }
}

/// 动作的 Schema 中间表示。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSchema {
    pub id: String,
    pub namespace: String,
    pub name: String,
    pub principal_types: Vec<String>,
    pub resource_types: Vec<String>,
    pub read: bool,
    pub write: bool,
    pub sensitive: bool,
}

impl ActionSchema {
    pub fn from_meta(meta: ActionMeta) -> Self {
        let resource_types = meta
            .resource_type
            .map(|r| vec![r.to_owned()])
            .unwrap_or_default();
        Self {
            id: meta.id.to_owned(),
            namespace: meta.namespace.to_owned(),
            name: meta.name.to_owned(),
            principal_types: Vec::new(),
            resource_types,
            read: meta.read,
            write: meta.write,
            sensitive: meta.sensitive,
        }
    }

    #[must_use]
    pub fn with_principal_types<I, S>(mut self, principals: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.principal_types
            .extend(principals.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn with_resource_types<I, S>(mut self, resources: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.resource_types
            .extend(resources.into_iter().map(Into::into));
        self
    }
}

/// 一组实体与动作的 Schema 片段，供启动期汇总构建 Cedar `Schema`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFragment {
    pub namespace: Option<String>,
    pub entities: Vec<EntityTypeSchema>,
    pub actions: Vec<ActionSchema>,
}

impl SchemaFragment {
    pub fn new(namespace: Option<String>) -> Self {
        Self {
            namespace,
            entities: Vec::new(),
            actions: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_entity(mut self, entity: EntityTypeSchema) -> Self {
        self.entities.push(entity);
        self
    }

    #[must_use]
    pub fn with_action(mut self, action: ActionSchema) -> Self {
        self.actions.push(action);
        self
    }
}

/// 启动期 Schema 片段注册表，收集所有主体、资源与动作声明并检测重复定义。
#[derive(Clone, Debug, Default)]
pub struct SchemaRegistry {
    entities: BTreeMap<String, EntityTypeSchema>,
    actions: BTreeMap<String, ActionSchema>,
    on_behalf_of_type: Option<String>,
}

impl SchemaRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_entity(&mut self, entity: EntityTypeSchema) -> Result<(), AuthzError> {
        super::entity::validate_entity_type(&entity.name)?;
        if let Some(existing) = self.entities.get(&entity.name) {
            if existing == &entity {
                return Ok(());
            }
            return Err(AuthzError::Schema(format!(
                "conflicting entity schema registered for {:?}",
                entity.name
            )));
        }
        self.entities.insert(entity.name.clone(), entity);
        Ok(())
    }

    pub fn register_action(&mut self, action: ActionSchema) -> Result<(), AuthzError> {
        if action.id.is_empty() || action.name.is_empty() {
            return Err(AuthzError::Schema(
                "action schema id and name must be non-empty".to_owned(),
            ));
        }
        if let Some(existing) = self.actions.get(&action.id) {
            if existing == &action {
                return Ok(());
            }
            return Err(AuthzError::Schema(format!(
                "conflicting action schema registered for {:?}",
                action.id
            )));
        }
        self.actions.insert(action.id.clone(), action);
        Ok(())
    }

    pub fn register_fragment(&mut self, fragment: SchemaFragment) -> Result<(), AuthzError> {
        for entity in fragment.entities {
            self.register_entity(entity)?;
        }
        for action in fragment.actions {
            self.register_action(action)?;
        }
        Ok(())
    }

    pub fn register_principal<P: AccessPrincipal>(&mut self) -> Result<(), AuthzError> {
        self.register_entity(P::schema_fragment())
    }

    pub fn register_resource<R: AccessResource>(&mut self) -> Result<(), AuthzError> {
        self.register_entity(R::schema_fragment())
    }

    pub fn register_action_set<A: ActionSet>(&mut self) -> Result<(), AuthzError> {
        for &meta in A::all_actions() {
            self.register_action(ActionSchema::from_meta(meta))?;
        }
        Ok(())
    }

    pub fn entity(&self, name: &str) -> Option<&EntityTypeSchema> {
        self.entities.get(name)
    }

    /// 显式指定 `context.on_behalf_of` 对应的 Cedar 实体类型（如 `"Employee"` / `"User"`）。
    /// 未指定时由 Schema 合成器按已注册主体类型自动推断。
    pub fn set_on_behalf_of_type(&mut self, entity_type: impl Into<String>) {
        self.on_behalf_of_type = Some(entity_type.into());
    }

    pub fn on_behalf_of_type(&self) -> Option<&str> {
        self.on_behalf_of_type.as_deref()
    }

    pub fn action(&self, id: &str) -> Option<&ActionSchema> {
        self.actions.get(id)
    }

    pub fn entities(&self) -> impl Iterator<Item = &EntityTypeSchema> {
        self.entities.values()
    }

    pub fn actions(&self) -> impl Iterator<Item = &ActionSchema> {
        self.actions.values()
    }

    pub fn to_fragment(&self) -> SchemaFragment {
        SchemaFragment {
            namespace: None,
            entities: self.entities.values().cloned().collect(),
            actions: self.actions.values().cloned().collect(),
        }
    }
}

/// 路由、Procedure 与资源的强制授权声明：必须显式绑定动作或给出公开理由。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RouteAuthDecl {
    Action(String),
    Public { reason: String },
}

impl RouteAuthDecl {
    pub fn action<A: ActionSet>(action: A) -> Self {
        Self::Action(action.action_id().to_owned())
    }

    pub fn action_id(id: impl Into<String>) -> Result<Self, AuthzError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(AuthzError::InvalidRouteAuthDecl(
                "action id must be non-empty".to_owned(),
            ));
        }
        Ok(Self::Action(id))
    }

    pub fn public(reason: impl Into<String>) -> Result<Self, AuthzError> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(AuthzError::InvalidRouteAuthDecl(
                "public route must provide a non-empty reason".to_owned(),
            ));
        }
        Ok(Self::Public { reason })
    }

    pub fn is_public(&self) -> bool {
        matches!(self, Self::Public { .. })
    }

    pub fn action_name(&self) -> Option<&str> {
        match self {
            Self::Action(id) => Some(id.as_str()),
            Self::Public { .. } => None,
        }
    }
}
