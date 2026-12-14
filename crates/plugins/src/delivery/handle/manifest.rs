use super::assemble::assemble_manifest;
use super::DeliveryHandle;
use crate::delivery::crypto::{validate_app_id, validate_channel, validate_pack_id};
use crate::delivery::{
    BundleRelease, DeliveryError, PackManifest, PackRelease, RevocationList,
    SignedDeliveryManifest, SignedPackManifest, TauriUpdaterManifest,
};
use bytes::Bytes;

#[derive(Clone)]
pub(super) struct CachedManifest {
    pub(super) bundle_id: Option<i64>,
    pub(super) runtime_id: Option<i64>,
    pub(super) revocation_seq: Option<u64>,
    pub(super) pack_ids: Vec<(String, i64)>,
    pub(super) signed: SignedDeliveryManifest,
    pub(super) tauri_json_bytes: Option<Bytes>,
}

#[derive(Clone)]
pub(super) struct CachedPackManifest {
    pub(super) pack_id: i64,
    pub(super) revocation_seq: Option<u64>,
    pub(super) signed: SignedPackManifest,
}

impl DeliveryHandle {
    /// 读取指定应用与渠道最新且未被吊销的热更新包。
    pub async fn latest_active_bundle(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<BundleRelease>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        let revocations = self.store.latest_revocation_list(app_id).await?;
        self.latest_active_bundle_with_rev(app_id, channel, revocations.as_ref())
            .await
    }

    async fn latest_active_bundle_with_rev(
        &self,
        app_id: &str,
        channel: &str,
        revocations: Option<&RevocationList>,
    ) -> Result<Option<BundleRelease>, DeliveryError> {
        let history = self.store.list_bundles(app_id, channel, 32).await?;
        for pkg in history {
            if let Some(rev) = revocations {
                if rev.is_bundle_revoked(&pkg) {
                    continue;
                }
            }
            return Ok(Some(pkg));
        }
        Ok(None)
    }

    /// 读取指定分包最新且未被吊销的发布记录。
    pub async fn latest_active_pack(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
    ) -> Result<Option<PackRelease>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_pack_id(pack_id)?;
        let revocations = self.store.latest_revocation_list(app_id).await?;
        self.latest_active_pack_with_rev(app_id, channel, pack_id, revocations.as_ref())
            .await
    }

    async fn latest_active_pack_with_rev(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        revocations: Option<&RevocationList>,
    ) -> Result<Option<PackRelease>, DeliveryError> {
        let history = self.store.list_packs(app_id, channel, pack_id, 32).await?;
        for pack in history {
            if let Some(rev) = revocations {
                if rev.is_pack_revoked(&pack) {
                    continue;
                }
            }
            return Ok(Some(pack));
        }
        Ok(None)
    }

    /// 组装并签名 `latest.json` 清单（自动合并当前渠道的底座发布、最新未吊销 OTA 包与活跃分包索引）。
    pub async fn build_signed_manifest(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<SignedDeliveryManifest>, DeliveryError> {
        Ok(self
            .build_cached_manifest(app_id, channel)
            .await?
            .map(|entry| entry.signed))
    }

    async fn build_cached_manifest(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<CachedManifest>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        let revocations = self.store.latest_revocation_list(app_id).await?;
        let rev_seq = revocations.as_ref().map(|r| r.sequence);
        let pkg = self
            .latest_active_bundle_with_rev(app_id, channel, revocations.as_ref())
            .await?;
        let release = self.store.latest_runtime_release(app_id, channel).await?;

        let pack_ids = self.store.list_pack_ids(app_id, channel).await?;
        let mut active_packs = Vec::with_capacity(pack_ids.len());
        let mut pack_key = Vec::with_capacity(pack_ids.len());
        for pid in pack_ids {
            if let Some(pack) = self
                .latest_active_pack_with_rev(app_id, channel, &pid, revocations.as_ref())
                .await?
            {
                pack_key.push((pid, pack.id));
                active_packs.push(pack);
            }
        }

        if pkg.is_none() && release.is_none() && active_packs.is_empty() {
            return Ok(None);
        }

        let bundle_id = pkg.as_ref().map(|p| p.id);
        let runtime_id = release.as_ref().map(|r| r.id);
        let cache_key = (app_id.to_owned(), channel.to_owned());

        {
            let cache = self.manifest_cache.read();
            if let Some(cached) = cache.get(&cache_key) {
                if cached.bundle_id == bundle_id
                    && cached.runtime_id == runtime_id
                    && cached.revocation_seq == rev_seq
                    && cached.pack_ids == pack_key
                {
                    return Ok(Some(cached.clone()));
                }
            }
        }

        let manifest = assemble_manifest(pkg, release, active_packs);
        let json_vec = serde_json::to_vec(&manifest)
            .map_err(|err| DeliveryError::Store(format!("serialize delivery manifest: {err}")))?;
        let signature_base64 = self
            .signing_key
            .as_ref()
            .map(|key| key.sign_base64(&json_vec));
        let json_bytes = Bytes::from(json_vec);

        let default_base = self.resolved_channel_base_url(app_id, channel);
        let tauri_json_bytes = manifest
            .to_tauri_updater(default_base.as_deref())
            .map(|t| serde_json::to_vec(&t))
            .transpose()
            .map_err(|err| DeliveryError::Store(format!("serialize tauri manifest: {err}")))?
            .map(Bytes::from);

        let entry = CachedManifest {
            bundle_id,
            runtime_id,
            revocation_seq: rev_seq,
            pack_ids: pack_key,
            signed: SignedDeliveryManifest {
                manifest,
                json_bytes,
                signature_base64,
            },
            tauri_json_bytes,
        };
        self.manifest_cache.write().insert(cache_key, entry.clone());
        Ok(Some(entry))
    }

    /// 组装并签名单个分包清单 `packs/<pack-id>/pack.json`。
    pub async fn build_signed_pack_manifest(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
    ) -> Result<Option<SignedPackManifest>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_pack_id(pack_id)?;
        let revocations = self.store.latest_revocation_list(app_id).await?;
        let rev_seq = revocations.as_ref().map(|r| r.sequence);
        let Some(pack) = self
            .latest_active_pack_with_rev(app_id, channel, pack_id, revocations.as_ref())
            .await?
        else {
            return Ok(None);
        };

        let cache_key = (app_id.to_owned(), channel.to_owned(), pack_id.to_owned());
        {
            let cache = self.pack_cache.read();
            if let Some(cached) = cache.get(&cache_key) {
                if cached.pack_id == pack.id && cached.revocation_seq == rev_seq {
                    return Ok(Some(cached.signed.clone()));
                }
            }
        }

        let manifest = PackManifest {
            id: pack.pack_id.clone(),
            version: pack.version,
            build: pack.build,
            min_shell_build: pack.min_shell_build,
            url: format!("assets/{}", pack.file_name),
            sha256: pack.sha256,
            size: pack.size_bytes,
            release_key_id: pack.release_key_id,
            entry: pack.entry,
            permissions: pack.permissions,
            notes: pack.notes,
            published_at: pack.created_at_ms,
        };
        let json_vec = serde_json::to_vec(&manifest)
            .map_err(|err| DeliveryError::Store(format!("serialize pack manifest: {err}")))?;
        let signature_base64 = self
            .signing_key
            .as_ref()
            .map(|key| key.sign_base64(&json_vec));
        let signed = SignedPackManifest {
            manifest,
            json_bytes: Bytes::from(json_vec),
            signature_base64,
        };
        self.pack_cache.write().insert(
            cache_key,
            CachedPackManifest {
                pack_id: pack.id,
                revocation_seq: rev_seq,
                signed: signed.clone(),
            },
        );
        Ok(Some(signed))
    }

    /// 生成 Tauri Updater 兼容 JSON 投影对象。
    pub async fn build_tauri_updater_manifest(
        &self,
        app_id: &str,
        channel: &str,
        base_url_override: Option<&str>,
    ) -> Result<Option<TauriUpdaterManifest>, DeliveryError> {
        let Some(signed) = self.build_signed_manifest(app_id, channel).await? else {
            return Ok(None);
        };
        let base = base_url_override
            .map(str::to_owned)
            .or_else(|| self.resolved_channel_base_url(app_id, channel));
        Ok(signed.manifest.to_tauri_updater(base.as_deref()))
    }

    /// 生成序列化后的 Tauri Updater 兼容 JSON 字节（默认走缓存零序列化热路径）。
    pub async fn build_tauri_updater_json(
        &self,
        app_id: &str,
        channel: &str,
        base_url_override: Option<&str>,
    ) -> Result<Option<Bytes>, DeliveryError> {
        if let Some(override_base) = base_url_override {
            let Some(proj) = self
                .build_tauri_updater_manifest(app_id, channel, Some(override_base))
                .await?
            else {
                return Ok(None);
            };
            let bytes = serde_json::to_vec(&proj)
                .map_err(|err| DeliveryError::Store(format!("serialize tauri manifest: {err}")))?;
            return Ok(Some(Bytes::from(bytes)));
        }
        Ok(self
            .build_cached_manifest(app_id, channel)
            .await?
            .and_then(|entry| entry.tauri_json_bytes))
    }

    /// 读取指定渠道的某语言发行说明 Markdown（供 `notes.<locale>.md` 端点返回）。
    pub async fn localized_notes(
        &self,
        app_id: &str,
        channel: &str,
        locale: &str,
    ) -> Result<Option<String>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        if let Some(pkg) = self.latest_active_bundle(app_id, channel).await? {
            if let Some(text) = pkg.localized_notes.get(locale) {
                return Ok(Some(text.clone()));
            }
        }
        if let Some(rel) = self.store.latest_runtime_release(app_id, channel).await? {
            if let Some(text) = rel.localized_notes.get(locale) {
                return Ok(Some(text.clone()));
            }
        }
        Ok(None)
    }

    fn resolved_channel_base_url(&self, app_id: &str, channel: &str) -> Option<String> {
        let base = self.public_base_url.as_deref()?;
        let base_trimmed = base.trim_end_matches('/');
        let prefix_trimmed = self.prefix.trim_end_matches('/');
        Some(format!(
            "{base_trimmed}{prefix_trimmed}/updates/{app_id}/{channel}"
        ))
    }

    pub(super) fn invalidate_channel_cache(&self, app_id: &str, channel: &str) {
        self.manifest_cache
            .write()
            .remove(&(app_id.to_owned(), channel.to_owned()));
    }

    pub(super) fn invalidate_pack_cache(&self, app_id: &str, channel: &str, pack_id: &str) {
        self.pack_cache.write().remove(&(
            app_id.to_owned(),
            channel.to_owned(),
            pack_id.to_owned(),
        ));
        self.invalidate_channel_cache(app_id, channel);
    }

    pub(super) fn invalidate_app_caches(&self, app_id: &str) {
        self.manifest_cache.write().retain(|(a, _), _| a != app_id);
        self.pack_cache.write().retain(|(a, _, _), _| a != app_id);
    }
}
