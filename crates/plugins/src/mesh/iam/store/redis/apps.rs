use super::scripts::{decode_manifest, encode_manifest};
use super::{redis_err, RedisIamStore};
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{validate_manifest, validate_non_empty};
use crate::mesh::iam::types::AppManifest;
use crate::redis::fred::prelude::HashesInterface;

impl RedisIamStore {
    pub(super) async fn load_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        let key = self.apps_key();
        let raw_values: Vec<String> = self
            .pool
            .hvals(&key)
            .await
            .map_err(redis_err("hvals apps"))?;
        let mut apps = Vec::with_capacity(raw_values.len());
        for raw in raw_values {
            apps.push(decode_manifest(&raw)?);
        }
        apps.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.app_slug.cmp(&b.app_slug))
        });
        Ok(apps)
    }

    pub(super) async fn register_app_impl(&self, manifest: AppManifest) -> Result<(), IamError> {
        validate_manifest(&manifest)?;
        let encoded = encode_manifest(&manifest)?;
        let key = self.apps_key();
        let _: i64 = self
            .pool
            .hset(&key, (manifest.app_slug.as_str(), encoded.as_str()))
            .await
            .map_err(redis_err("hset app"))?;
        Ok(())
    }

    pub(super) async fn delete_app(&self, app_slug: &str) -> Result<bool, IamError> {
        validate_non_empty("app_slug", app_slug)?;
        let key = self.apps_key();
        let removed: i64 = self
            .pool
            .hdel(&key, app_slug)
            .await
            .map_err(redis_err("hdel app"))?;
        Ok(removed > 0)
    }
}
