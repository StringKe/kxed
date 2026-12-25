use super::{SqlDeliveryStore, decode_bundle, decode_pack, decode_runtime_release, store_err};
use crate::delivery::store::DeliveryStore;
use crate::delivery::{BundleRelease, DeliveryError, PackRelease, RuntimeRelease};
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use crate::seaorm::sql::statement;

impl SqlDeliveryStore {
    pub(super) async fn insert_bundle(&self, record: BundleRelease) -> Result<(), DeliveryError> {
        if let Some(latest) = self.latest_bundle(&record.app_id, &record.channel).await? {
            if record.build <= latest.build {
                return Err(DeliveryError::RollbackRejected {
                    app_id: record.app_id,
                    channel: record.channel,
                    attempted: record.build,
                    latest: latest.build,
                });
            }
        }
        let backend = self.db.get_database_backend();
        let localized_json = serde_json::to_string(&record.localized_notes)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let sql = format!(
            "INSERT INTO {} (id, app_id, channel, bundle_format, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, notes, localized_notes_json, created_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            self.tables.bundles
        );
        let values = vec![
            Value::from(record.id),
            Value::from(record.app_id.clone()),
            Value::from(record.channel.clone()),
            Value::from(record.bundle_format.as_str().to_owned()),
            Value::from(record.version),
            Value::from(i64::try_from(record.build).unwrap_or(i64::MAX)),
            Value::from(record.min_runtime),
            Value::from(record.sha256),
            Value::from(i64::try_from(record.size_bytes).unwrap_or(i64::MAX)),
            Value::from(record.file_name),
            Value::from(record.release_key_id),
            Value::from(record.notes),
            Value::from(localized_json),
            Value::from(record.created_at_ms),
        ];
        if let Err(err) = self.db.execute_raw(statement(backend, &sql, values)).await {
            if let Ok(Some(latest)) = self.latest_bundle(&record.app_id, &record.channel).await {
                if record.build <= latest.build {
                    return Err(DeliveryError::RollbackRejected {
                        app_id: record.app_id,
                        channel: record.channel,
                        attempted: record.build,
                        latest: latest.build,
                    });
                }
            }
            return Err(store_err(err));
        }
        Ok(())
    }

    pub(super) async fn query_bundles(
        &self,
        app_id: &str,
        channel: &str,
        limit: usize,
    ) -> Result<Vec<BundleRelease>, DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT id, app_id, channel, bundle_format, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, notes, localized_notes_json, created_at_ms \
             FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT ?",
            self.tables.bundles
        );
        let rows = self
            .db
            .query_all_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(app_id.to_owned()),
                    Value::from(channel.to_owned()),
                    Value::from(i64::try_from(limit).unwrap_or(100)),
                ],
            ))
            .await
            .map_err(store_err)?;
        rows.iter().map(decode_bundle).collect()
    }

    pub(super) async fn insert_runtime_release(
        &self,
        release: RuntimeRelease,
    ) -> Result<(), DeliveryError> {
        if let Some(latest) = self
            .latest_runtime_release(&release.app_id, &release.channel)
            .await?
        {
            if release.build <= latest.build {
                return Err(DeliveryError::RollbackRejected {
                    app_id: release.app_id,
                    channel: release.channel,
                    attempted: release.build,
                    latest: latest.build,
                });
            }
        }
        let backend = self.db.get_database_backend();
        let localized_json = serde_json::to_string(&release.localized_notes)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let platforms_json = serde_json::to_string(&release.platforms)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let sql = format!(
            "INSERT INTO {} (id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            self.tables.runtimes
        );
        let values = vec![
            Value::from(release.id),
            Value::from(release.app_id.clone()),
            Value::from(release.channel.clone()),
            Value::from(release.version),
            Value::from(i64::try_from(release.build).unwrap_or(i64::MAX)),
            Value::from(release.notes),
            Value::from(localized_json),
            Value::from(platforms_json),
            Value::from(release.created_at_ms),
        ];
        if let Err(err) = self.db.execute_raw(statement(backend, &sql, values)).await {
            if let Ok(Some(latest)) = self
                .latest_runtime_release(&release.app_id, &release.channel)
                .await
            {
                if release.build <= latest.build {
                    return Err(DeliveryError::RollbackRejected {
                        app_id: release.app_id,
                        channel: release.channel,
                        attempted: release.build,
                        latest: latest.build,
                    });
                }
            }
            return Err(store_err(err));
        }
        Ok(())
    }

    pub(super) async fn query_latest_runtime_release(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<RuntimeRelease>, DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms \
             FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT 1",
            self.tables.runtimes
        );
        let row = self
            .db
            .query_one_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(app_id.to_owned()),
                    Value::from(channel.to_owned()),
                ],
            ))
            .await
            .map_err(store_err)?;
        row.as_ref().map(decode_runtime_release).transpose()
    }

    pub(super) async fn insert_pack(&self, pack: PackRelease) -> Result<(), DeliveryError> {
        if let Some(latest) = self
            .latest_pack(&pack.app_id, &pack.channel, &pack.pack_id)
            .await?
        {
            if pack.build <= latest.build {
                return Err(DeliveryError::RollbackRejected {
                    app_id: pack.app_id,
                    channel: format!("{}/packs/{}", pack.channel, pack.pack_id),
                    attempted: pack.build,
                    latest: latest.build,
                });
            }
        }
        let backend = self.db.get_database_backend();
        let permissions_json = serde_json::to_string(&pack.permissions)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let sql = format!(
            "INSERT INTO {} (id, app_id, channel, pack_id, version, build, min_shell_build, sha256, size_bytes, file_name, release_key_id, entry, permissions_json, notes, created_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            self.tables.packs
        );
        let values = vec![
            Value::from(pack.id),
            Value::from(pack.app_id.clone()),
            Value::from(pack.channel.clone()),
            Value::from(pack.pack_id.clone()),
            Value::from(pack.version),
            Value::from(i64::try_from(pack.build).unwrap_or(i64::MAX)),
            Value::from(i64::try_from(pack.min_shell_build).unwrap_or(i64::MAX)),
            Value::from(pack.sha256),
            Value::from(i64::try_from(pack.size_bytes).unwrap_or(i64::MAX)),
            Value::from(pack.file_name),
            Value::from(pack.release_key_id),
            Value::from(pack.entry),
            Value::from(permissions_json),
            Value::from(pack.notes),
            Value::from(pack.created_at_ms),
        ];
        if let Err(err) = self.db.execute_raw(statement(backend, &sql, values)).await {
            if let Ok(Some(latest)) = self
                .latest_pack(&pack.app_id, &pack.channel, &pack.pack_id)
                .await
            {
                if pack.build <= latest.build {
                    return Err(DeliveryError::RollbackRejected {
                        app_id: pack.app_id,
                        channel: format!("{}/packs/{}", pack.channel, pack.pack_id),
                        attempted: pack.build,
                        latest: latest.build,
                    });
                }
            }
            return Err(store_err(err));
        }
        Ok(())
    }

    pub(super) async fn query_packs(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        limit: usize,
    ) -> Result<Vec<PackRelease>, DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT id, app_id, channel, pack_id, version, build, min_shell_build, sha256, size_bytes, file_name, release_key_id, entry, permissions_json, notes, created_at_ms \
             FROM {} WHERE app_id = ? AND channel = ? AND pack_id = ? ORDER BY build DESC LIMIT ?",
            self.tables.packs
        );
        let rows = self
            .db
            .query_all_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(app_id.to_owned()),
                    Value::from(channel.to_owned()),
                    Value::from(pack_id.to_owned()),
                    Value::from(i64::try_from(limit).unwrap_or(100)),
                ],
            ))
            .await
            .map_err(store_err)?;
        rows.iter().map(decode_pack).collect()
    }

    pub(super) async fn query_pack_ids(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Vec<String>, DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT DISTINCT pack_id FROM {} WHERE app_id = ? AND channel = ? ORDER BY pack_id ASC",
            self.tables.packs
        );
        let rows = self
            .db
            .query_all_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(app_id.to_owned()),
                    Value::from(channel.to_owned()),
                ],
            ))
            .await
            .map_err(store_err)?;
        rows.iter()
            .map(|row| row.try_get_by_index::<String>(0).map_err(store_err))
            .collect()
    }
}
