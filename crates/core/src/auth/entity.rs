use super::AuthzError;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};
use std::sync::Arc;

pub const MAX_ENTITY_TYPE_BYTES: usize = 128;
pub const MAX_ENTITY_ID_BYTES: usize = 256;
pub const MAX_SYSTEM_CALL_NAME_BYTES: usize = 128;
pub const MAX_SYSTEM_CALL_REASON_BYTES: usize = 256;

/// Cedar 实体唯一标识：`{entity_type}::"{id}"`。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityUid {
    pub entity_type: Arc<str>,
    pub id: Arc<str>,
}

impl Serialize for EntityUid {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            entity_type: &'a str,
            id: &'a str,
        }
        Wire {
            entity_type: &self.entity_type,
            id: &self.id,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EntityUid {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            entity_type: String,
            id: String,
        }
        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.entity_type, wire.id).map_err(serde::de::Error::custom)
    }
}

/// 主体唯一标识（与 [`EntityUid`] 同构，强调其作为请求主体的语义角色）。
pub type PrincipalUid = EntityUid;

impl EntityUid {
    pub fn new(
        entity_type: impl Into<Arc<str>>,
        id: impl Into<Arc<str>>,
    ) -> Result<Self, AuthzError> {
        let entity_type = entity_type.into();
        let id = id.into();
        validate_entity_type(&entity_type)?;
        validate_entity_id(&id)?;
        Ok(Self { entity_type, id })
    }

    /// 供已由类型或宏静态约束的实体类型构造标识，跳过类型名格式校验，仍校验 id 非空且长度合规。
    pub fn from_static_type(
        entity_type: &'static str,
        id: impl Into<Arc<str>>,
    ) -> Result<Self, AuthzError> {
        let id = id.into();
        validate_entity_id(&id)?;
        Ok(Self {
            entity_type: Arc::from(entity_type),
            id,
        })
    }

    pub fn entity_type(&self) -> &str {
        &self.entity_type
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn entity_type_arc(&self) -> &Arc<str> {
        &self.entity_type
    }

    pub fn id_arc(&self) -> &Arc<str> {
        &self.id
    }
}

impl Display for EntityUid {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::\"{}\"", self.entity_type, self.id)
    }
}

/// 校验 Cedar 实体类型名：允许由 `::` 分隔的标识符段，每段以 ASCII 字母开头，后接字母、数字或下划线。
pub fn is_valid_entity_type(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_ENTITY_TYPE_BYTES {
        return false;
    }
    name.split("::").all(|segment| {
        let bytes = segment.as_bytes();
        !bytes.is_empty()
            && bytes[0].is_ascii_alphabetic()
            && bytes
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

pub(crate) fn validate_entity_type(name: &str) -> Result<(), AuthzError> {
    if is_valid_entity_type(name) {
        Ok(())
    } else {
        Err(AuthzError::InvalidEntityUid(format!(
            "invalid entity type {name:?}: expected 1..={MAX_ENTITY_TYPE_BYTES} bytes of Cedar identifier segments"
        )))
    }
}

pub(crate) fn validate_entity_id(id: &str) -> Result<(), AuthzError> {
    if id.is_empty()
        || id.len() > MAX_ENTITY_ID_BYTES
        || id.bytes().any(|b| b.is_ascii_control())
    {
        return Err(AuthzError::InvalidEntityUid(format!(
            "invalid entity id: must be 1..={MAX_ENTITY_ID_BYTES} bytes without ASCII control characters"
        )));
    }
    Ok(())
}

/// 轻量属性值表示，用于资源属性、上下文扩展属性与过滤 AST 字面量。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttrValue {
    Bool(bool),
    Int(i64),
    String(String),
    Entity(EntityUid),
    Set(Vec<AttrValue>),
    Null,
}

impl From<bool> for AttrValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for AttrValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<i32> for AttrValue {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<String> for AttrValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for AttrValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<EntityUid> for AttrValue {
    fn from(value: EntityUid) -> Self {
        Self::Entity(value)
    }
}

impl<T: Into<AttrValue>> From<Vec<T>> for AttrValue {
    fn from(values: Vec<T>) -> Self {
        Self::Set(values.into_iter().map(Into::into).collect())
    }
}

/// 资源属性与数据库列的映射元数据，供 TPE 残差翻译器下推 SQL `WHERE`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnMapping {
    pub attr_name: Cow<'static, str>,
    pub column_name: Cow<'static, str>,
    pub attr_type: super::AttrType,
    pub nullable: bool,
}

impl ColumnMapping {
    pub fn new(
        attr_name: &'static str,
        column_name: &'static str,
        attr_type: super::AttrType,
        nullable: bool,
    ) -> Self {
        Self {
            attr_name: Cow::Borrowed(attr_name),
            column_name: Cow::Borrowed(column_name),
            attr_type,
            nullable,
        }
    }
}

/// 强类型认证主体契约。每种账户表对应独立实现，映射为独立 Cedar `EntityType`。
pub trait AccessPrincipal: Send + Sync + 'static {
    const ENTITY_TYPE: &'static str;
    const GROUPS: &'static [&'static str] = &[];

    fn principal_id(&self) -> String;

    fn principal_uid(&self) -> Result<PrincipalUid, AuthzError> {
        PrincipalUid::new(Self::ENTITY_TYPE, self.principal_id())
    }

    fn schema_fragment() -> super::EntityTypeSchema {
        super::EntityTypeSchema::new(Self::ENTITY_TYPE).with_member_of(Self::GROUPS.iter().copied())
    }
}

/// 强类型受控资源契约。声明 Cedar `EntityType`、实例属性及可下推到 SQL 的列映射元数据。
pub trait AccessResource: Send + Sync + 'static {
    const ENTITY_TYPE: &'static str;
    const TABLE_NAME: Option<&'static str> = None;

    fn resource_id(&self) -> String;

    fn resource_uid(&self) -> Result<EntityUid, AuthzError> {
        EntityUid::new(Self::ENTITY_TYPE, self.resource_id())
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        BTreeMap::new()
    }

    fn column_mappings() -> Vec<ColumnMapping> {
        Vec::new()
    }

    fn schema_fragment() -> super::EntityTypeSchema {
        let mut schema = super::EntityTypeSchema::new(Self::ENTITY_TYPE);
        if let Some(table) = Self::TABLE_NAME {
            schema = schema.with_table(table);
        }
        for mapping in Self::column_mappings() {
            schema = schema.with_column_mapping(mapping);
        }
        schema
    }
}

/// 单个动作的静态元数据，包含读写与敏感操作标记。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActionMeta {
    pub id: &'static str,
    pub namespace: &'static str,
    pub name: &'static str,
    pub resource_type: Option<&'static str>,
    pub read: bool,
    pub write: bool,
    pub sensitive: bool,
}

impl ActionMeta {
    /// 返回标准 Cedar Action UID 字符串（如 `Record::Action::"Delete"`）。
    pub fn cedar_action_uid(&self) -> String {
        if self.namespace.is_empty() {
            format!("Action::\"{}\"", self.name)
        } else {
            format!("{}::Action::\"{}\"", self.namespace, self.name)
        }
    }
}

/// 强类型动作集合契约，通常由 `#[derive(ActionSet)]` 生成。
pub trait ActionSet: Copy + Eq + Send + Sync + 'static {
    const NAMESPACE: &'static str;
    const RESOURCE_TYPE: Option<&'static str> = None;

    fn action_meta(self) -> ActionMeta;
    fn all_actions() -> &'static [ActionMeta];

    fn action_id(self) -> &'static str {
        self.action_meta().id
    }
}

/// 系统内部后台任务的具名逃生口，映射到 `System::<name>` 参与 Cedar 策略评估并强制审计。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SystemCall {
    name: Arc<str>,
    reason: Arc<str>,
}

impl Serialize for SystemCall {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            name: &'a str,
            reason: &'a str,
        }
        Wire {
            name: &self.name,
            reason: &self.reason,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SystemCall {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            reason: String,
        }
        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.name, wire.reason).map_err(serde::de::Error::custom)
    }
}

impl SystemCall {
    pub const ENTITY_TYPE: &'static str = "System";

    pub fn new(
        name: impl Into<Arc<str>>,
        reason: impl Into<Arc<str>>,
    ) -> Result<Self, AuthzError> {
        let name = name.into();
        let reason = reason.into();
        if name.is_empty()
            || name.len() > MAX_SYSTEM_CALL_NAME_BYTES
            || name
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(AuthzError::InvalidSystemCall(format!(
                "system call name must be 1..={MAX_SYSTEM_CALL_NAME_BYTES} bytes without whitespace or control characters"
            )));
        }
        let trimmed = reason.trim();
        if trimmed.is_empty() || reason.len() > MAX_SYSTEM_CALL_REASON_BYTES {
            return Err(AuthzError::InvalidSystemCall(format!(
                "system call reason must be 1..={MAX_SYSTEM_CALL_REASON_BYTES} non-whitespace bytes"
            )));
        }
        Ok(Self { name, reason })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn principal_uid(&self) -> PrincipalUid {
        PrincipalUid {
            entity_type: Arc::from(Self::ENTITY_TYPE),
            id: Arc::clone(&self.name),
        }
    }

    pub fn to_actor(&self) -> crate::audit::Actor {
        crate::audit::Actor::new(Self::ENTITY_TYPE, Arc::clone(&self.name))
            .expect("SystemCall name is validated")
    }
}
