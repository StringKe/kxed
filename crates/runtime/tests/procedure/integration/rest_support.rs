use kxed_core::auth::{
    AccessResource, AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    ColumnMapping, DenyReason, FilterPlan, FilterRequest,
};
use std::collections::BTreeMap;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::ProcedureBind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RestItem {
    pub id: u64,
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemFilter {
    #[garde(range(min = 1, max = 100))]
    #[serde(default = "default_page")]
    pub page: u32,
    #[garde(skip)]
    #[serde(default)]
    pub active: bool,
    #[garde(skip)]
    #[serde(default)]
    pub tags: Vec<String>,
    #[garde(length(chars, max = 32))]
    #[serde(default)]
    pub q: Option<String>,
}

fn default_page() -> u32 {
    1
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRestItem {
    #[garde(length(chars, min = 1, max = 32))]
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchRestItem {
    #[garde(length(chars, min = 1, max = 32))]
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SlugPath {
    #[garde(length(chars, min = 1, max = 64))]
    pub slug: String,
}

#[derive(Clone, Debug)]
pub struct OwnedItem {
    pub id: u64,
    pub owner: &'static str,
}

impl AccessResource for OwnedItem {
    const ENTITY_TYPE: &'static str = "OwnedItem";

    fn resource_id(&self) -> String {
        self.id.to_string()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        BTreeMap::from([("owner".to_owned(), AttrValue::String(self.owner.to_owned()))])
    }

    fn column_mappings() -> Vec<ColumnMapping> {
        Vec::new()
    }
}

pub struct RestItemTable;

#[derive(Debug)]
pub struct Found<T>(pub OwnedItem, std::marker::PhantomData<T>);

impl ProcedureBind for Found<RestItemTable> {
    type Key = u64;
    type Resource = OwnedItem;

    async fn bind(_ctx: &AppCtx, key: u64) -> Result<Self, AppErr> {
        let item = match key {
            1 => OwnedItem {
                id: 1,
                owner: "ann",
            },
            2 => OwnedItem {
                id: 2,
                owner: "bob",
            },
            _ => return Err(AppErr::not_found()),
        };
        Ok(Self(item, std::marker::PhantomData))
    }

    fn resource(&self) -> &OwnedItem {
        &self.0
    }
}

pub struct RestAuthorizer;

impl Authorizer for RestAuthorizer {
    fn inspect<'a>(
        &'a self,
        req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let subject = req.principal.id();
            let owner = req.resource_attrs.get("owner").and_then(|v| match v {
                AttrValue::String(s) => Some(s.as_str()),
                _ => None,
            });
            let is_owner = owner.is_some_and(|o| o == subject);
            let is_staff = subject == "sam";
            let allowed = match req.action.as_str() {
                "view" => is_owner || is_staff,
                "update" => is_owner,
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["rest-allow".to_owned()], 1))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}
