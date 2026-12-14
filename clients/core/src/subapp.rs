//! 子应用与小游戏安全容器核心：`pack.json` Capability ACL 校验、`kxed_sub_rpc` 独立路由、高危能力宿主确认与 `atDocumentStart` 冻结脚本生成器。

use crate::ota::{PackManifest, RevocationList};
pub use crate::subapp_bridge::SubAppBridgeScript;
use kxed_core::{AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 严禁子应用触碰的主壳特权能力与契约前缀。
const FORBIDDEN_SUBAPP_PREFIXES: &[&str] = &[
    "kxed_rpc",
    "session.",
    "keychain.",
    "ota.",
    "host.",
    "admin.",
];

/// 高危能力列表：除 `pack.json` 声明外，必须经由主壳原生确认 UI 放行。
const HIGH_RISK_CAPABILITIES: &[&str] = &["payment.request", "privacy.authorize"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafeAreaInsets {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubAppMetadata {
    pub app_id: String,
    pub version: String,
    pub entry: String,
    pub capabilities: BTreeSet<String>,
    pub connect_src: Vec<String>,
}

/// 从签名分包的 `pack.json` 解析出的 Capability ACL 校验器。
#[derive(Clone, Debug)]
pub struct PackAcl {
    meta: SubAppMetadata,
    procedure_caps: BTreeMap<String, String>,
}

impl PackAcl {
    pub fn from_manifest(manifest: &PackManifest) -> Result<Self, AppErr> {
        let entry = manifest
            .entry
            .clone()
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| "index.html".to_owned());
        let capabilities = manifest.permissions.iter().cloned().collect();
        let mut procedure_caps = BTreeMap::new();
        procedure_caps.insert(
            "sub.profile.get".to_owned(),
            "auth.profile_readonly".to_owned(),
        );
        procedure_caps.insert("sub.storage.get".to_owned(), "storage.scoped".to_owned());
        procedure_caps.insert("sub.storage.set".to_owned(), "storage.scoped".to_owned());
        procedure_caps.insert(
            "sub.payment.request".to_owned(),
            "payment.request".to_owned(),
        );
        procedure_caps.insert(
            "sub.privacy.authorize".to_owned(),
            "privacy.authorize".to_owned(),
        );
        Ok(Self {
            meta: SubAppMetadata {
                app_id: manifest.id.clone(),
                version: manifest.version.clone(),
                entry,
                capabilities,
                connect_src: manifest.connect_src.clone(),
            },
            procedure_caps,
        })
    }

    pub fn from_pack_json(bytes: &[u8]) -> Result<Self, AppErr> {
        let manifest: PackManifest = serde_json::from_slice(bytes).map_err(|err| {
            AppErr::bad_request(format!("invalid pack.json: {err}"))
                .with_code("invalid_pack_manifest")
        })?;
        Self::from_manifest(&manifest)
    }

    #[must_use]
    pub fn with_procedure_capability(
        mut self,
        procedure: impl Into<String>,
        capability: impl Into<String>,
    ) -> Self {
        self.procedure_caps
            .insert(procedure.into(), capability.into());
        self
    }

    pub fn metadata(&self) -> &SubAppMetadata {
        &self.meta
    }

    pub fn allows_capability(&self, cap: &str) -> bool {
        self.meta.capabilities.contains(cap)
    }

    pub fn required_capability(&self, procedure: &str) -> Result<&str, AppErr> {
        if FORBIDDEN_SUBAPP_PREFIXES
            .iter()
            .any(|prefix| procedure.starts_with(prefix))
        {
            return Err(AppErr::forbidden().with_code("subapp_host_rpc_forbidden"));
        }
        self.procedure_caps
            .get(procedure)
            .map(String::as_str)
            .ok_or_else(|| AppErr::forbidden().with_code("capability_denied"))
    }

    pub fn authorize_procedure(&self, procedure: &str) -> Result<String, AppErr> {
        let cap = self.required_capability(procedure)?.to_owned();
        if !self.allows_capability(&cap) {
            return Err(AppErr::new(
                StatusCode::FORBIDDEN,
                format!(
                    "sub-app `{}` lacks capability `{cap}` for `{procedure}`",
                    self.meta.app_id
                ),
            )
            .with_code("capability_denied"));
        }
        Ok(cap)
    }

    pub fn strict_csp(&self) -> String {
        let connect = if self.meta.connect_src.is_empty() {
            "'none'".to_owned()
        } else {
            self.meta.connect_src.join(" ")
        };
        format!(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src {connect}"
        )
    }
}

/// 高危能力（如 `payment.request`、`privacy.authorize`）的主壳原生确认回调。
pub trait HostConfirmation: Send + Sync {
    fn confirm<'a>(
        &'a self,
        app_id: &'a str,
        capability: &'a str,
        input: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<bool, AppErr>> + Send + 'a>>;
}

pub trait SubAppHandler: Send + Sync {
    fn handle<'a>(
        &'a self,
        app_id: &'a str,
        procedure: &'a str,
        input: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubAppCallOutcome {
    pub capability: String,
    pub value: Value,
}

/// 独立的 `kxed_sub_rpc` 路由：隔离主壳通道、校验 ACL、拦截吊销与高危二次确认。
pub struct SubAppRouter {
    acls: BTreeMap<String, PackAcl>,
    revoked_apps: BTreeSet<String>,
    confirmation: Option<Arc<dyn HostConfirmation>>,
    handler: Arc<dyn SubAppHandler>,
}

impl SubAppRouter {
    pub fn new(handler: Arc<dyn SubAppHandler>) -> Self {
        Self {
            acls: BTreeMap::new(),
            revoked_apps: BTreeSet::new(),
            confirmation: None,
            handler,
        }
    }

    #[must_use]
    pub fn with_confirmation(mut self, confirmation: Arc<dyn HostConfirmation>) -> Self {
        self.confirmation = Some(confirmation);
        self
    }

    pub fn register_pack(&mut self, acl: PackAcl) {
        self.acls.insert(acl.meta.app_id.clone(), acl);
    }

    pub fn apply_revocations(&mut self, revocations: &RevocationList) {
        for app_id in &revocations.revoked_packs {
            self.revoked_apps.insert(app_id.clone());
            self.acls.remove(app_id);
        }
    }

    pub fn is_allowed_open(&self, app_id: &str) -> Result<&PackAcl, AppErr> {
        if self.revoked_apps.contains(app_id) {
            return Err(AppErr::new(
                StatusCode::FORBIDDEN,
                format!("sub-app `{app_id}` is revoked"),
            )
            .with_code("subapp_revoked"));
        }
        self.acls.get(app_id).ok_or_else(|| {
            AppErr::new(
                StatusCode::NOT_FOUND,
                format!("sub-app `{app_id}` is not registered"),
            )
            .with_code("subapp_not_found")
        })
    }

    pub async fn call(
        &self,
        app_id: &str,
        procedure: &str,
        input: Value,
    ) -> Result<SubAppCallOutcome, AppErr> {
        let acl = self.is_allowed_open(app_id)?;
        let cap = acl.authorize_procedure(procedure)?;
        if HIGH_RISK_CAPABILITIES.contains(&cap.as_str()) {
            let Some(confirm) = &self.confirmation else {
                return Err(AppErr::new(
                    StatusCode::FORBIDDEN,
                    format!("high-risk capability `{cap}` requires a host confirmation handler"),
                )
                .with_code("host_confirmation_required"));
            };
            if !confirm.confirm(app_id, &cap, &input).await? {
                return Err(AppErr::new(
                    StatusCode::FORBIDDEN,
                    format!("user denied capability `{cap}` for sub-app `{app_id}`"),
                )
                .with_code("user_denied"));
            }
        }
        let value = self.handler.handle(app_id, procedure, input).await?;
        Ok(SubAppCallOutcome {
            capability: cap,
            value,
        })
    }
}
