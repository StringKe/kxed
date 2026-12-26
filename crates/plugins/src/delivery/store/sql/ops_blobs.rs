use super::{SqlDeliveryStore, store_err};
use crate::delivery::crypto::sha256_hex;
use crate::delivery::store::{DeliveryStore, pack_blob_key};
use crate::delivery::{DeliveryError, RevocationList};
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, Value};
use crate::seaorm::sql::statement;
use bytes::Bytes;

impl SqlDeliveryStore {
    pub(super) async fn upsert_revocation_list(
        &self,
        list: RevocationList,
    ) -> Result<(), DeliveryError> {
        if let Some(existing) = self.latest_revocation_list(&list.app_id).await?
            && list.sequence <= existing.sequence
        {
            return Err(DeliveryError::RevocationSequenceRejected {
                app_id: list.app_id,
                attempted: list.sequence,
                latest: existing.sequence,
            });
        }
        let backend = self.db.get_database_backend();
        let keys_json = serde_json::to_string(&list.revoked_keys)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let pkgs_json = serde_json::to_string(&list.revoked_packages)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let packs_json = serde_json::to_string(&list.revoked_packs)
            .map_err(|err| DeliveryError::Store(err.to_string()))?;
        let seq_val = i64::try_from(list.sequence).unwrap_or(i64::MAX);
        if backend == DbBackend::MySql {
            let upd = format!(
                "UPDATE {} SET sequence = ?, revoked_keys_json = ?, revoked_packages_json = ?, revoked_packs_json = ?, updated_at_ms = ? \
                 WHERE app_id = ? AND sequence < ?",
                self.tables.revocations
            );
            let res = self
                .db
                .execute_raw(statement(
                    backend,
                    &upd,
                    vec![
                        Value::from(seq_val),
                        Value::from(keys_json.clone()),
                        Value::from(pkgs_json.clone()),
                        Value::from(packs_json.clone()),
                        Value::from(list.updated_at_ms),
                        Value::from(list.app_id.clone()),
                        Value::from(seq_val),
                    ],
                ))
                .await
                .map_err(store_err)?;
            if res.rows_affected() == 0 {
                let ins = format!(
                    "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, revoked_packs_json, updated_at_ms) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                    self.tables.revocations
                );
                if let Err(err) = self
                    .db
                    .execute_raw(statement(
                        backend,
                        &ins,
                        vec![
                            Value::from(list.app_id.clone()),
                            Value::from(seq_val),
                            Value::from(keys_json),
                            Value::from(pkgs_json),
                            Value::from(packs_json),
                            Value::from(list.updated_at_ms),
                        ],
                    ))
                    .await
                {
                    if let Ok(Some(existing)) = self.latest_revocation_list(&list.app_id).await
                        && list.sequence <= existing.sequence
                    {
                        return Err(DeliveryError::RevocationSequenceRejected {
                            app_id: list.app_id,
                            attempted: list.sequence,
                            latest: existing.sequence,
                        });
                    }
                    return Err(store_err(err));
                }
            }
            return Ok(());
        }

        let sql = format!(
            "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, revoked_packs_json, updated_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (app_id) DO UPDATE SET sequence = EXCLUDED.sequence, revoked_keys_json = EXCLUDED.revoked_keys_json, \
             revoked_packages_json = EXCLUDED.revoked_packages_json, revoked_packs_json = EXCLUDED.revoked_packs_json, \
             updated_at_ms = EXCLUDED.updated_at_ms \
             WHERE {}.sequence < EXCLUDED.sequence",
            self.tables.revocations, self.tables.revocations
        );
        let res = self
            .db
            .execute_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(list.app_id.clone()),
                    Value::from(seq_val),
                    Value::from(keys_json),
                    Value::from(pkgs_json),
                    Value::from(packs_json),
                    Value::from(list.updated_at_ms),
                ],
            ))
            .await
            .map_err(store_err)?;
        if res.rows_affected() == 0
            && let Some(existing) = self.latest_revocation_list(&list.app_id).await?
        {
            return Err(DeliveryError::RevocationSequenceRejected {
                app_id: list.app_id,
                attempted: list.sequence,
                latest: existing.sequence,
            });
        }
        Ok(())
    }

    pub(super) async fn query_latest_revocation_list(
        &self,
        app_id: &str,
    ) -> Result<Option<RevocationList>, DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT app_id, sequence, revoked_keys_json, revoked_packages_json, revoked_packs_json, updated_at_ms \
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
        let packs_raw: Option<String> = row.try_get_by_index(4).map_err(store_err)?;
        let revoked_packs: Vec<String> = match packs_raw.as_deref() {
            Some(raw) if !raw.trim().is_empty() => {
                serde_json::from_str(raw).map_err(|err| DeliveryError::Store(err.to_string()))?
            }
            _ => Vec::new(),
        };
        Ok(Some(RevocationList {
            app_id: row.try_get_by_index(0).map_err(store_err)?,
            sequence: u64::try_from(row.try_get_by_index::<i64>(1).map_err(store_err)?)
                .unwrap_or(0),
            revoked_keys: serde_json::from_str(&keys_raw)
                .map_err(|err| DeliveryError::Store(err.to_string()))?,
            revoked_packages: serde_json::from_str(&pkgs_raw)
                .map_err(|err| DeliveryError::Store(err.to_string()))?,
            revoked_packs,
            updated_at_ms: row.try_get_by_index(5).map_err(store_err)?,
        }))
    }

    pub(super) async fn upsert_blob(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
        bytes: Bytes,
    ) -> Result<(), DeliveryError> {
        let backend = self.db.get_database_backend();
        let sql = match backend {
            DbBackend::MySql => format!(
                "INSERT IGNORE INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?)",
                self.tables.blobs
            ),
            _ => format!(
                "INSERT INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?) \
                 ON CONFLICT (app_id, channel, file_name) DO NOTHING",
                self.tables.blobs
            ),
        };
        let res = self
            .db
            .execute_raw(statement(
                backend,
                &sql,
                vec![
                    Value::from(app_id.to_owned()),
                    Value::from(channel.to_owned()),
                    Value::from(file_name.to_owned()),
                    Value::from(bytes.to_vec()),
                ],
            ))
            .await
            .map_err(store_err)?;
        if res.rows_affected() > 0 {
            return Ok(());
        }
        let attempted_sha256 = sha256_hex(&bytes);
        let Some(existing) = self.query_blob(app_id, channel, file_name).await? else {
            return Err(DeliveryError::Store(format!(
                "immutable asset insert returned 0 rows without existing entry: {app_id}/{channel}/{file_name}"
            )));
        };
        let existing_sha256 = sha256_hex(&existing);
        if existing_sha256 == attempted_sha256 {
            return Ok(());
        }
        Err(DeliveryError::AssetConflict {
            app_id: app_id.to_owned(),
            channel: channel.to_owned(),
            file_name: file_name.to_owned(),
            existing_sha256,
            attempted_sha256,
        })
    }

    pub(super) async fn query_blob(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
    ) -> Result<Option<Bytes>, DeliveryError> {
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
        Ok(Some(Bytes::from(bytes)))
    }

    pub(super) async fn upsert_pack_blob(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        file_name: &str,
        bytes: Bytes,
    ) -> Result<(), DeliveryError> {
        let key = pack_blob_key(pack_id, file_name);
        self.upsert_blob(app_id, channel, &key, bytes)
            .await
            .map_err(|err| match err {
                DeliveryError::AssetConflict {
                    existing_sha256,
                    attempted_sha256,
                    ..
                } => DeliveryError::AssetConflict {
                    app_id: app_id.to_owned(),
                    channel: format!("{channel}/packs/{pack_id}"),
                    file_name: file_name.to_owned(),
                    existing_sha256,
                    attempted_sha256,
                },
                other => other,
            })
    }

    pub(super) async fn query_pack_blob_with_sha256(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        file_name: &str,
    ) -> Result<Option<(Bytes, String)>, DeliveryError> {
        let key = pack_blob_key(pack_id, file_name);
        let Some(bytes) = self.query_blob(app_id, channel, &key).await? else {
            return Ok(None);
        };
        let digest = sha256_hex(&bytes);
        Ok(Some((bytes, digest)))
    }
}
