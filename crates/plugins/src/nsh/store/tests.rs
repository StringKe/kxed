use super::*;
use crate::delivery::{DeliveryHandle, MemoryDeliveryStore};
use crate::nsh::NshHandle;
use std::sync::Arc;

async fn stores() -> Vec<Arc<dyn NshStore>> {
    let shared = DeliveryHandle::new(Arc::new(MemoryDeliveryStore::new()), None, "/delivery");
    vec![
        Arc::new(MemoryNshStore::new()),
        NshHandle::from_delivery(Arc::new(shared)).store().clone(),
        #[cfg(all(feature = "nsh-sql", feature = "seaorm-sqlite"))]
        {
            let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
            let sql = SqlNshStore::new(db);
            sql.ensure_schema().await.unwrap();
            Arc::new(sql)
        },
    ]
}

fn winner<T>(
    records: [T; 2],
    results: (Result<(), NshError>, Result<(), NshError>),
) -> (T, NshError) {
    let [first, second] = records;
    match results {
        (Ok(()), Err(error)) => (first, error),
        (Err(error), Ok(())) => (second, error),
        other => panic!("同一版本只能写入一次，实际结果 {other:?}"),
    }
}

const APP: &str = "com.example.notes";
const CHANNEL: &str = "stable";

#[tokio::test]
async fn concurrent_packages_keep_one_record_per_build_in_descending_order() -> Result<(), NshError>
{
    for store in stores().await {
        let mut history = Vec::new();
        for build in 1..=4 {
            let records = [0, 1].map(|side| NshPackageRecord {
                id: 2 * build as i64 + side,
                app_id: APP.into(),
                channel: CHANNEL.into(),
                version: format!("1.0.{build}"),
                build,
                min_runtime: "0.2.0".into(),
                sha256: crate::nsh::sha256_hex(&[side as u8]),
                size_bytes: 1,
                file_name: format!("{build}-{side}.nshpkg"),
                release_key_id: None,
                notes: Some(format!("包 {side}")),
                localized_notes: Default::default(),
                created_at_ms: build as i64,
            });
            let outcomes = tokio::join!(
                store.put_package(records[0].clone()),
                store.put_package(records[1].clone())
            );
            let (accepted, error) = winner(records, outcomes);
            assert!(
                matches!(error, NshError::RollbackRejected { attempted, latest, .. } if attempted == build && latest == build),
                "{error:?}"
            );
            assert_eq!(
                store.latest_package(APP, CHANNEL).await?,
                Some(accepted.clone())
            );
            history.insert(0, accepted);
            for limit in 0..=history.len() + 1 {
                assert_eq!(
                    store.list_packages(APP, CHANNEL, limit).await?,
                    history[..limit.min(history.len())]
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_app_releases_return_the_accepted_payload_and_rollback_error(
) -> Result<(), NshError> {
    for store in stores().await {
        for build in 1..=4 {
            let records = [0, 1].map(|side| NshAppRelease {
                id: 2 * build as i64 + side,
                app_id: APP.into(),
                channel: CHANNEL.into(),
                version: format!("1.0.{build}"),
                build,
                notes: Some(format!("版本 {side}")),
                localized_notes: Default::default(),
                platforms: Default::default(),
                created_at_ms: build as i64,
            });
            let outcomes = tokio::join!(
                store.put_app_release(records[0].clone()),
                store.put_app_release(records[1].clone())
            );
            let (accepted, error) = winner(records, outcomes);
            assert!(
                matches!(error, NshError::RollbackRejected { attempted, latest, .. } if attempted == build && latest == build),
                "{error:?}"
            );
            assert_eq!(
                store.latest_app_release(APP, CHANNEL).await?,
                Some(accepted)
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_revocations_never_replace_an_accepted_sequence() -> Result<(), NshError> {
    for store in stores().await {
        for sequence in 1..=4 {
            let lists = ["a", "b"].map(|key| NshRevocationList {
                app_id: APP.into(),
                sequence,
                revoked_keys: vec![key.into()],
                revoked_packages: Vec::new(),
                signature: None,
                updated_at_ms: sequence as i64,
            });
            let outcomes = tokio::join!(
                store.put_revocation_list(lists[0].clone()),
                store.put_revocation_list(lists[1].clone())
            );
            let (accepted, error) = winner(lists, outcomes);
            assert!(
                matches!(error, NshError::RevocationSequenceRejected { attempted, latest, .. } if attempted == sequence && latest == sequence),
                "{error:?}"
            );
            assert_eq!(store.latest_revocation_list(APP).await?, Some(accepted));
        }
    }
    Ok(())
}
