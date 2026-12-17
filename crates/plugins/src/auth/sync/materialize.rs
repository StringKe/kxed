use super::{AppAuthzManifest, RoleTemplateManifest};
use crate::auth::engine::{EntityStatus, EntityStore, StoredEntity, StoredPolicyTemplate};
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, AuthzError, BoxFuture, EntityUid};
use std::collections::{BTreeMap, BTreeSet};

/// `AuthSyncHub` 清单入库时的物化扩展点（允许将 [`AppAuthzManifest`] 同事务投影为业务实体）。
pub trait ManifestMaterializer: Send + Sync + 'static {
    /// 将单份 [`AppAuthzManifest`]（及可选原始清单实体）物化写入 `EntityStore`。
    fn materialize<'a>(
        &'a self,
        store: &'a dyn EntityStore,
        manifest: &'a AppAuthzManifest,
        manifest_entity: Option<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>>;
}

/// 内置 `App` / `AppRole` 清单物化配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRoleMaterializeConfig {
    /// 应用实体类型名（默认 `"App"`）。
    pub app_entity_type: String,
    /// 应用角色实体类型名（默认 `"AppRole"`）。
    pub app_role_entity_type: String,
    /// 物化 `App` 时从已有实体保留的属性名列表（默认保留 `"allowed_methods"`）。
    pub preserve_app_attrs: Vec<String>,
    /// 新建 `App` 实体时补齐的默认属性（已有实体优先走 `preserve_app_attrs`）。
    pub default_app_attrs: BTreeMap<String, AttrValue>,
}

impl Default for AppRoleMaterializeConfig {
    fn default() -> Self {
        let mut default_app_attrs = BTreeMap::new();
        default_app_attrs.insert("allowed_methods".to_owned(), AttrValue::Set(Vec::new()));
        Self {
            app_entity_type: "App".to_owned(),
            app_role_entity_type: "AppRole".to_owned(),
            preserve_app_attrs: vec!["allowed_methods".to_owned()],
            default_app_attrs,
        }
    }
}

impl AppRoleMaterializeConfig {
    #[must_use]
    pub fn with_app_entity_type(mut self, entity_type: impl Into<String>) -> Self {
        self.app_entity_type = entity_type.into();
        self
    }

    #[must_use]
    pub fn with_app_role_entity_type(mut self, entity_type: impl Into<String>) -> Self {
        self.app_role_entity_type = entity_type.into();
        self
    }

    #[must_use]
    pub fn with_preserve_app_attrs<I, S>(mut self, attrs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.preserve_app_attrs = attrs.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn with_default_app_attr(
        mut self,
        key: impl Into<String>,
        value: impl Into<AttrValue>,
    ) -> Self {
        self.default_app_attrs.insert(key.into(), value.into());
        self
    }
}

/// 内置清单物化器：将 [`AppAuthzManifest`] 原子物化为 `App` 与 `AppRole` 实体，
/// 保留已有 `disabled` 状态与受保护属性，并将缺失的旧活跃角色平滑标记为 `deprecated`（绝不静默删除）。
#[derive(Clone, Debug, Default)]
pub struct AppRoleManifestMaterializer {
    config: AppRoleMaterializeConfig,
}

impl AppRoleManifestMaterializer {
    pub fn new(config: AppRoleMaterializeConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &AppRoleMaterializeConfig {
        &self.config
    }

    fn build_app_entity(
        &self,
        app_slug: &str,
        manifest: &AppAuthzManifest,
        existing_app: Option<&StoredEntity>,
    ) -> Result<StoredEntity, AuthzError> {
        let uid = EntityUid::new(self.config.app_entity_type.as_str(), app_slug)?;
        let app_status = existing_app
            .and_then(|e| match e.attrs.get("status") {
                Some(AttrValue::String(s)) if s == "disabled" => Some("disabled"),
                _ => None,
            })
            .unwrap_or("active");

        let mut entity = StoredEntity::new(uid).with_attr("status", app_status);
        for (key, default_val) in &self.config.default_app_attrs {
            entity.attrs.insert(key.clone(), default_val.clone());
        }
        if let Some(existing) = existing_app {
            for attr_name in &self.config.preserve_app_attrs {
                if let Some(val) = existing.attrs.get(attr_name) {
                    entity.attrs.insert(attr_name.clone(), val.clone());
                }
            }
            let mut meta = existing.metadata_value();
            if !meta.is_object() {
                meta = serde_json::Value::Object(serde_json::Map::new());
            }
            update_app_metadata(&mut meta, manifest);
            entity = entity.with_metadata_json(meta);
        } else {
            let mut meta = serde_json::Value::Object(serde_json::Map::new());
            update_app_metadata(&mut meta, manifest);
            entity = entity.with_metadata_json(meta);
        }
        Ok(entity)
    }

    fn build_role_entity(
        &self,
        app_uid: &EntityUid,
        app_slug: &str,
        tpl: &RoleTemplateManifest,
        existing_role: Option<&StoredEntity>,
        is_disabled: bool,
    ) -> Result<StoredEntity, AuthzError> {
        let role_key = tpl.role_key.trim();
        let role_id = format!("{app_slug}:{role_key}");
        let uid = EntityUid::new(self.config.app_role_entity_type.as_str(), role_id.as_str())?;
        let status_str = if is_disabled { "disabled" } else { "active" };
        let mut meta = existing_role
            .map(StoredEntity::metadata_value)
            .filter(serde_json::Value::is_object)
            .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
        if let Some(obj) = meta.as_object_mut() {
            obj.insert(
                "display_name".to_owned(),
                tpl.display_name
                    .as_ref()
                    .map(|name| serde_json::Value::String(name.clone()))
                    .unwrap_or(serde_json::Value::Null),
            );
            if let Some(scope_type) = tpl
                .scope_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                obj.insert(
                    "scope_type".to_owned(),
                    serde_json::Value::String(scope_type.to_owned()),
                );
            } else {
                obj.remove("scope_type");
            }
            if tpl
                .policy_template
                .as_deref()
                .is_some_and(|src| !src.trim().is_empty())
            {
                obj.insert(
                    "policy_template_id".to_owned(),
                    serde_json::Value::String(role_id),
                );
            } else {
                obj.remove("policy_template_id");
            }
        }
        Ok(StoredEntity::new(uid)
            .with_attr("app", AttrValue::Entity(app_uid.clone()))
            .with_attr("status", status_str)
            .with_metadata_json(meta)
            .with_status(EntityStatus::Active))
    }
}

fn update_app_metadata(meta: &mut serde_json::Value, manifest: &AppAuthzManifest) {
    if let Some(obj) = meta.as_object_mut() {
        obj.insert(
            "display_name".to_owned(),
            manifest
                .display_name
                .as_ref()
                .map(|s| serde_json::Value::String(s.clone()))
                .unwrap_or(serde_json::Value::Null),
        );
        obj.insert(
            "admin_url".to_owned(),
            manifest
                .admin_url
                .as_ref()
                .map(|s| serde_json::Value::String(s.clone()))
                .unwrap_or(serde_json::Value::Null),
        );
        obj.insert(
            "build_version".to_owned(),
            serde_json::Value::String(manifest.build_version.clone()),
        );
    }
}

impl ManifestMaterializer for AppRoleManifestMaterializer {
    fn materialize<'a>(
        &'a self,
        store: &'a dyn EntityStore,
        manifest: &'a AppAuthzManifest,
        manifest_entity: Option<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            let app_slug = manifest.app_slug.trim();
            if app_slug.is_empty() {
                return Err(AuthzError::InvalidEntityUid(
                    "manifest app_slug must not be empty".to_owned(),
                ));
            }
            if let Some(ref ent) = manifest_entity {
                if ent.uid.id() != app_slug {
                    return Err(AuthzError::InvalidEntityUid(format!(
                        "manifest entity id `{}` does not match app_slug `{app_slug}`",
                        ent.uid.id()
                    )));
                }
            }

            let existing_apps = store
                .list_entities_by_type(&self.config.app_entity_type)
                .await?;
            let existing_app = existing_apps.iter().find(|e| e.uid.id() == app_slug);
            let app_entity = self.build_app_entity(app_slug, manifest, existing_app)?;
            let app_uid = app_entity.uid.clone();

            let existing_roles = store
                .list_entities_by_type(&self.config.app_role_entity_type)
                .await?;
            let mut existing_role_map: BTreeMap<String, &StoredEntity> = BTreeMap::new();
            let mut disabled_role_ids: BTreeSet<String> = BTreeSet::new();
            for role in &existing_roles {
                let belongs = matches!(
                    role.attrs.get("app"),
                    Some(AttrValue::Entity(uid)) if uid.id() == app_slug
                );
                if belongs {
                    existing_role_map.insert(role.uid.id().to_owned(), role);
                    if matches!(
                        role.attrs.get("status"),
                        Some(AttrValue::String(s)) if s == "disabled"
                    ) {
                        disabled_role_ids.insert(role.uid.id().to_owned());
                    }
                }
            }

            let mut entities = Vec::with_capacity(manifest.role_templates.len() + 2);
            entities.push(app_entity);

            let mut incoming_role_ids = BTreeSet::new();
            for tpl in &manifest.role_templates {
                let role_key = tpl.role_key.trim();
                if role_key.is_empty() {
                    continue;
                }
                let expected_role_id = format!("{app_slug}:{role_key}");
                let is_disabled = disabled_role_ids.contains(&expected_role_id);
                let existing_role = existing_role_map.get(&expected_role_id).copied();
                let role_entity =
                    self.build_role_entity(&app_uid, app_slug, tpl, existing_role, is_disabled)?;
                incoming_role_ids.insert(role_entity.uid.id().to_owned());
                entities.push(role_entity);
            }

            // 缺失的旧活跃角色仅标记为 deprecated，保留存量授权边与审计可追溯性。
            for role in existing_roles {
                let belongs = matches!(
                    role.attrs.get("app"),
                    Some(AttrValue::Entity(uid)) if uid.id() == app_slug
                );
                let is_active = matches!(
                    role.attrs.get("status"),
                    Some(AttrValue::String(s)) if s == "active"
                );
                if belongs && is_active && !incoming_role_ids.contains(role.uid.id()) {
                    let mut deprecated = role;
                    deprecated.attrs.insert(
                        "status".to_owned(),
                        AttrValue::String("deprecated".to_owned()),
                    );
                    deprecated.status = EntityStatus::Deprecated { replaced_by: None };
                    entities.push(deprecated);
                }
            }

            if let Some(ent) = manifest_entity {
                entities.push(ent);
            }

            store
                .upsert_entities_atomic(entities, actor, reason)
                .await?;

            for tpl in &manifest.role_templates {
                let role_key = tpl.role_key.trim();
                let Some(src) = tpl.policy_template.as_deref().map(str::trim) else {
                    continue;
                };
                if role_key.is_empty() || src.is_empty() {
                    continue;
                }
                let template = StoredPolicyTemplate::new(format!("{app_slug}:{role_key}"), src)
                    .with_app_slug(app_slug);
                store.put_policy_template(template, actor, reason).await?;
            }
            Ok(())
        })
    }
}
