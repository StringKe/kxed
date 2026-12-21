use crate::redis::fred::error::Error as FredError;
use crate::redis::fred::prelude::{ClientLike, FromValue, KeysInterface};
use crate::redis::fred::util::redis_keyslot;
use futures_util::future::try_join_all;
use std::collections::BTreeMap;

pub(crate) fn key_slot(key: &str) -> u16 {
    redis_keyslot(key.as_bytes())
}

#[cfg(test)]
pub(crate) fn is_same_slot<K: AsRef<str>>(keys: &[K]) -> bool {
    let Some((first, rest)) = keys.split_first() else {
        return true;
    };
    let slot = key_slot(first.as_ref());
    rest.iter().all(|k| key_slot(k.as_ref()) == slot)
}

pub(crate) fn group_keys_by_slot<K: AsRef<str>>(keys: &[K]) -> BTreeMap<u16, Vec<usize>> {
    let mut by_slot: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for (idx, key) in keys.iter().enumerate() {
        by_slot.entry(key_slot(key.as_ref())).or_default().push(idx);
    }
    by_slot
}

fn slot_batches<K: AsRef<str>>(
    clustered: bool,
    keys: &[K],
) -> Option<Vec<(Vec<usize>, Vec<String>)>> {
    if !clustered || keys.len() <= 1 {
        return None;
    }
    let groups = group_keys_by_slot(keys);
    if groups.len() <= 1 {
        return None;
    }
    Some(
        groups
            .into_values()
            .map(|indices| {
                let batch = indices
                    .iter()
                    .map(|&i| keys[i].as_ref().to_owned())
                    .collect();
                (indices, batch)
            })
            .collect(),
    )
}

pub(crate) async fn mget_values<C, K, V>(
    client: &C,
    keys: &[K],
) -> Result<Vec<Option<V>>, FredError>
where
    C: ClientLike + KeysInterface + Clone + Send + Sync + 'static,
    K: AsRef<str>,
    V: FromValue + Send + 'static,
{
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let Some(batches) = slot_batches(client.is_clustered(), keys) else {
        let owned: Vec<String> = keys.iter().map(|k| k.as_ref().to_owned()).collect();
        return client.mget(owned).await;
    };
    let results = try_join_all(batches.into_iter().map(|(indices, slot_keys)| {
        let client = client.clone();
        async move {
            let values: Vec<Option<V>> = client.mget(slot_keys).await?;
            Ok::<_, FredError>((indices, values))
        }
    }))
    .await?;
    let mut out: Vec<Option<V>> = (0..keys.len()).map(|_| None).collect();
    for (indices, values) in results {
        for (idx, val) in indices.into_iter().zip(values) {
            out[idx] = val;
        }
    }
    Ok(out)
}

pub(crate) async fn del_keys_batch<C, K>(client: &C, keys: &[K]) -> Result<u64, FredError>
where
    C: ClientLike + KeysInterface + Clone + Send + Sync + 'static,
    K: AsRef<str>,
{
    if keys.is_empty() {
        return Ok(0);
    }
    let Some(batches) = slot_batches(client.is_clustered(), keys) else {
        let owned: Vec<String> = keys.iter().map(|k| k.as_ref().to_owned()).collect();
        let removed: i64 = client.del(owned).await?;
        return Ok(removed.max(0) as u64);
    };
    let counts = try_join_all(batches.into_iter().map(|(_, slot_keys)| {
        let client = client.clone();
        async move {
            let removed: i64 = client.del(slot_keys).await?;
            Ok::<_, FredError>(removed.max(0) as u64)
        }
    }))
    .await?;
    Ok(counts.into_iter().sum())
}
