use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, EntityUid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 实体生命周期状态（支持角色平滑弃用与平移）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityStatus {
    #[default]
    Active,
    Deprecated {
        replaced_by: Option<EntityUid>,
    },
}

/// 持久化实体记录（主体、角色、组或资源快照）。
/// 参与 Cedar 求值的强类型属性存 `attrs`；展示/辅助字段存 `metadata_json`，不参与求值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEntity {
    pub uid: EntityUid,
    pub attrs: BTreeMap<String, AttrValue>,
    #[serde(default = "default_metadata_json")]
    pub metadata_json: String,
    pub parents: BTreeSet<EntityUid>,
    pub status: EntityStatus,
}

fn default_metadata_json() -> String {
    "{}".to_owned()
}

impl StoredEntity {
    pub fn new(uid: EntityUid) -> Self {
        Self {
            uid,
            attrs: BTreeMap::new(),
            metadata_json: default_metadata_json(),
            parents: BTreeSet::new(),
            status: EntityStatus::Active,
        }
    }

    #[must_use]
    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }

    /// 整体设置不参与 Cedar 求值的展示/辅助元数据 JSON（自动序列化为 JSON 字符串，兼容 SQL 与 Postcard Mesh 传输）。
    #[must_use]
    pub fn with_metadata_json(mut self, metadata: serde_json::Value) -> Self {
        self.metadata_json = serde_json::to_string(&metadata).unwrap_or_else(|_| "{}".to_owned());
        self
    }

    /// 解析 `metadata_json` 为 `serde_json::Value`（非法 JSON 时回落为空对象 `{}`）。
    pub fn metadata_value(&self) -> serde_json::Value {
        serde_json::from_str(&self.metadata_json)
            .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()))
    }

    /// 向 `metadata_json` 对象中写入单个辅助字段（不进入 Cedar 实体属性，也不参与求值）。
    #[must_use]
    pub fn with_metadata_field(
        mut self,
        key: impl Into<String>,
        value: impl Into<serde_json::Value>,
    ) -> Self {
        let mut parsed = self.metadata_value();
        if !parsed.is_object() {
            parsed = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(obj) = parsed.as_object_mut() {
            obj.insert(key.into(), value.into());
        }
        self.metadata_json = serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_owned());
        self
    }

    #[must_use]
    pub fn with_parent(mut self, parent: EntityUid) -> Self {
        self.parents.insert(parent);
        self
    }

    #[must_use]
    pub fn with_status(mut self, status: EntityStatus) -> Self {
        self.status = status;
        self
    }
}

/// 成员归属或角色授予边（携带 TTL 与授予来源治理字段）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEdge {
    pub child: EntityUid,
    pub parent: EntityUid,
    /// 可空过期时间（UTC 微秒）；`None` 表示永不过期。
    pub expires_at_us: Option<i64>,
    pub granted_by_type: String,
    pub granted_by_id: String,
    pub reason: String,
}

impl StoredEdge {
    pub fn new(
        child: EntityUid,
        parent: EntityUid,
        actor: &Actor,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            child,
            parent,
            expires_at_us: None,
            granted_by_type: actor.entity_type().to_owned(),
            granted_by_id: actor.entity_id().unwrap_or("system").to_owned(),
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn with_expires_at_us(mut self, expires_at_us: i64) -> Self {
        self.expires_at_us = Some(expires_at_us);
        self
    }

    pub fn is_expired(&self, now_us: i64) -> bool {
        self.expires_at_us.is_some_and(|exp| exp <= now_us)
    }
}

/// 持久化策略记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPolicy {
    pub id: String,
    pub source: String,
    pub revision: u64,
    pub enabled: bool,
}

/// 持久化 Spoke 应用授权清单（独立于 `kxed_auth_entities` 存储，不进入 `StoreDelta` 广播）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredManifest {
    pub app_slug: String,
    pub build_version: String,
    pub digest: String,
    pub manifest_json: String,
    pub revision: u64,
    pub updated_at: i64,
}

/// 持久化 Cedar 策略模板（含 `?principal` / `?resource` 槽位，用于职责模板与作用域解耦）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPolicyTemplate {
    pub id: String,
    /// 可选所属应用 `app_slug`：`None` 表示全局模板，`Some(slug)` 表示仅对指定应用生效。
    #[serde(default)]
    pub app_slug: Option<String>,
    pub source: String,
    pub revision: u64,
    pub enabled: bool,
}

impl StoredPolicyTemplate {
    pub fn new(id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            app_slug: None,
            source: source.into(),
            revision: 0,
            enabled: true,
        }
    }

    #[must_use]
    pub fn with_app_slug(mut self, app_slug: impl Into<String>) -> Self {
        self.app_slug = Some(app_slug.into());
        self
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// 持久化 Cedar 策略模板链接（将模板槽位绑定至具体主体与资源作用域，避免笛卡尔积权限泄漏）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTemplateLink {
    pub link_id: String,
    pub template_id: String,
    #[serde(default)]
    pub principal: Option<EntityUid>,
    #[serde(default)]
    pub resource: Option<EntityUid>,
    #[serde(default)]
    pub expires_at_us: Option<i64>,
    pub granted_by_type: String,
    pub granted_by_id: String,
    pub reason: String,
}

impl StoredTemplateLink {
    pub fn new(
        link_id: impl Into<String>,
        template_id: impl Into<String>,
        principal: Option<EntityUid>,
        resource: Option<EntityUid>,
        actor: &Actor,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            link_id: link_id.into(),
            template_id: template_id.into(),
            principal,
            resource,
            expires_at_us: None,
            granted_by_type: actor.entity_type().to_owned(),
            granted_by_id: actor.entity_id().unwrap_or("system").to_owned(),
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn with_expires_at_us(mut self, expires_at_us: i64) -> Self {
        self.expires_at_us = Some(expires_at_us);
        self
    }

    pub fn is_expired(&self, now_us: i64) -> bool {
        self.expires_at_us.is_some_and(|exp| exp <= now_us)
    }
}

/// 实体、边、策略与策略模板链接的同步快照（支持全量与增量同步，不含应用清单）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreDelta {
    /// 发布该快照的 Hub 权威实例标识（Hub 首次启动生成并持久化，库重建即变）。
    #[serde(default)]
    pub authority_id: Option<String>,
    pub revision: u64,
    #[serde(default)]
    pub is_full: bool,
    #[serde(default)]
    pub entities: Vec<StoredEntity>,
    #[serde(default)]
    pub edges: Vec<StoredEdge>,
    #[serde(default)]
    pub policies: Vec<StoredPolicy>,
    #[serde(default)]
    pub policy_templates: Vec<StoredPolicyTemplate>,
    #[serde(default)]
    pub template_links: Vec<StoredTemplateLink>,
    #[serde(default)]
    pub deleted_entities: Vec<EntityUid>,
    #[serde(default)]
    pub deleted_edges: Vec<(EntityUid, EntityUid)>,
    #[serde(default)]
    pub deleted_policy_templates: Vec<String>,
    #[serde(default)]
    pub deleted_template_links: Vec<String>,
}
