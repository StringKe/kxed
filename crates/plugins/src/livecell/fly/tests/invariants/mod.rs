mod hosts;
mod hub;
mod identity;
mod landing;
mod navigation;
mod panels;
mod profile;
mod redirects;
mod renewal;
mod revocation;
mod roles;
mod tenant;

use super::{service::Directory, sso::boot_cookie_app};
use crate::{auth::MemoryAuthStore, livecell::FlySsoConfig};
use kxed_core::http::Router;
use kxed_core::testing::RunningPluginHarness;
use std::sync::Arc;

async fn boot(sso: &FlySsoConfig) -> (RunningPluginHarness, Router) {
    boot_cookie_app(
        "fly_invariants",
        96,
        Arc::new(MemoryAuthStore::new(64).unwrap()),
        Arc::new(Directory::default()),
        sso.clone(),
    )
    .await
}
