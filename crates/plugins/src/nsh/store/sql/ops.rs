use super::{decode_package, decode_release, store_err, SqlNshStore};
use crate::nsh::store::{NshStore, NshStoreFuture};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, Value};
use crate::seaorm::sql::statement;

impl NshStore for SqlNshStore {
    fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(latest) = self.latest_package(&record.app_id, &record.channel).await? {
                if record.build <= latest.build {
                    return Err(NshError::RollbackRejected {
                        app_id: record.app_id,
                        channel: record.channel,
                        attempted: record.build,
                        latest: latest.build,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let localized_json = serde_json::to_string(&record.localized_notes)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = format!(
                "INSERT INTO {} (id, app_id, channel, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, notes, localized_notes_json, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                self.tables.packages
            );
            let values = vec![
                Value::from(record.id),
                Value::from(record.app_id),
                Value::from(record.channel),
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
            self.db
                .execute_raw(statement(backend, &sql, values))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_package<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshPackageRecord>> {
        Box::pin(async move {
            let mut rows = self.list_packages(app_id, channel, 1).await?;
            Ok(rows.pop())
        })
    }

    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT id, app_id, channel, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, localized_notes_json, notes, created_at_ms \
                 FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT ?",
                self.tables.packages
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
            rows.iter().map(decode_package).collect()
        })
    }

    fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(latest) = self
                .latest_app_release(&release.app_id, &release.channel)
                .await?
            {
                if release.build <= latest.build {
                    return Err(NshError::RollbackRejected {
                        app_id: release.app_id,
                        channel: release.channel,
                        attempted: release.build,
                        latest: latest.build,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let localized_json = serde_json::to_string(&release.localized_notes)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let platforms_json = serde_json::to_string(&release.platforms)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = format!(
                "INSERT INTO {} (id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                self.tables.app_releases
            );
            let values = vec![
                Value::from(release.id),
                Value::from(release.app_id),
                Value::from(release.channel),
                Value::from(release.version),
                Value::from(i64::try_from(release.build).unwrap_or(i64::MAX)),
                Value::from(release.notes),
                Value::from(localized_json),
                Value::from(platforms_json),
                Value::from(release.created_at_ms),
            ];
            self.db
                .execute_raw(statement(backend, &sql, values))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_app_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshAppRelease>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms \
                 FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT 1",
                self.tables.app_releases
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
            row.as_ref().map(decode_release).transpose()
        })
    }

    fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(existing) = self.latest_revocation_list(&list.app_id).await? {
                if list.sequence <= existing.sequence {
                    return Err(NshError::RevocationSequenceRejected {
                        app_id: list.app_id,
                        attempted: list.sequence,
                        latest: existing.sequence,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let keys_json = serde_json::to_string(&list.revoked_keys)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let pkgs_json = serde_json::to_string(&list.revoked_packages)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = match backend {
                DbBackend::MySql => format!(
                    "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON DUPLICATE KEY UPDATE sequence = VALUES(sequence), revoked_keys_json = VALUES(revoked_keys_json), \
                     revoked_packages_json = VALUES(revoked_packages_json), signature = VALUES(signature), updated_at_ms = VALUES(updated_at_ms)",
                    self.tables.revocations
                ),
                _ => format!(
                    "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (app_id) DO UPDATE SET sequence = EXCLUDED.sequence, revoked_keys_json = EXCLUDED.revoked_keys_json, \
                     revoked_packages_json = EXCLUDED.revoked_packages_json, signature = EXCLUDED.signature, updated_at_ms = EXCLUDED.updated_at_ms",
                    self.tables.revocations
                ),
            };
            self.db
                .execute_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(list.app_id),
                        Value::from(i64::try_from(list.sequence).unwrap_or(i64::MAX)),
                        Value::from(keys_json),
                        Value::from(pkgs_json),
                        Value::from(list.signature),
                        Value::from(list.updated_at_ms),
                    ],
                ))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> NshStoreFuture<'a, Option<NshRevocationList>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms \
                 FROM {} WHERE app_id = ?",
                self.tables.revocations
            );
            let Some(row) = self
                .db
                .query_one_raw(statement(
                    backend,
                    &sql,
                    vec![Value::from(app_id.to_owned())],
                ))
                .await
                .map_err(store_err)?
            else {
                return Ok(None);
            };
            let keys_raw: String = row.try_get_by_index(2).map_err(store_err)?;
            let pkgs_raw: String = row.try_get_by_index(3).map_err(store_err)?;
            Ok(Some(NshRevocationList {
                app_id: row.try_get_by_index(0).map_err(store_err)?,
                sequence: u64::try_from(row.try_get_by_index::<i64>(1).map_err(store_err)?)
                    .unwrap_or(0),
                revoked_keys: serde_json::from_str(&keys_raw)
                    .map_err(|err| NshError::Store(err.to_string()))?,
                revoked_packages: serde_json::from_str(&pkgs_raw)
                    .map_err(|err| NshError::Store(err.to_string()))?,
                signature: row.try_get_by_index(4).map_err(store_err)?,
                updated_at_ms: row.try_get_by_index(5).map_err(store_err)?,
            }))
        })
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Vec<u8>,
    ) -> NshStoreFuture<'a, ()> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = match backend {
                DbBackend::MySql => format!(
                    "INSERT INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?) \
                     ON DUPLICATE KEY UPDATE payload = VALUES(payload)",
                    self.tables.blobs
                ),
                _ => format!(
                    "INSERT INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?) \
                     ON CONFLICT (app_id, channel, file_name) DO UPDATE SET payload = EXCLUDED.payload",
                    self.tables.blobs
                ),
            };
            self.db
                .execute_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                        Value::from(file_name.to_owned()),
                        Value::from(bytes),
                    ],
                ))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> NshStoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT payload FROM {} WHERE app_id = ? AND channel = ? AND file_name = ?",
                self.tables.blobs
            );
            let Some(row) = self
                .db
                .query_one_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                        Value::from(file_name.to_owned()),
                    ],
                ))
                .await
                .map_err(store_err)?
            else {
                return Ok(None);
            };
            let bytes: Vec<u8> = row.try_get_by_index(0).map_err(store_err)?;
            Ok(Some(bytes))
        })
    }
}
