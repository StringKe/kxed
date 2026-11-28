use kxed_core::access::{AccessError, Decision, Grants, GuardAccess, Policy};
use kxed_core::{AppCtx, AppErr, Identity};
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

pub struct RestItemPolicy;

impl Policy<OwnedItem> for RestItemPolicy {
    async fn check(
        &self,
        who: &Identity,
        grants: &Grants,
        action: &str,
        item: &OwnedItem,
    ) -> Decision {
        let is_owner = who.subject() == item.owner;
        match action {
            "view" if is_owner || grants.has_role("staff") => Decision::Allow,
            "update" if is_owner => Decision::Allow,
            _ => Decision::Deny,
        }
    }
}

pub struct RestRoles;

impl GuardAccess for RestRoles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let roles: &[&str] = match identity.subject() {
            "sam" => &["staff"],
            _ => &[],
        };
        Ok(Grants::new(roles.iter().copied(), std::iter::empty::<&str>()).unwrap())
    }
}
