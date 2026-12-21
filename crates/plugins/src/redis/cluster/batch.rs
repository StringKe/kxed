//! 拓扑感知批量多键辅助：单机/主备/哨兵及 Cluster 单槽保持单次批量，Cluster 跨槽分组并发并还原顺序或累计删除数。

use super::group_keys_by_slot;
use fred::error::{Error, ErrorKind};
use fred::interfaces::KeysInterface;
use fred::prelude::ClientLike;
use fred::types::{FromValue, Value};
use tokio::task::JoinSet;

/// Cluster 跨槽并发批量操作的最大在途槽位批次数，防止大批量键瞬间打满连接缓冲。
const MAX_CONCURRENT_SLOT_BATCHES: usize = 32;

type MgetBatch<V> = Result<(Vec<usize>, Vec<Option<V>>), Error>;

/// Cluster 安全的批量 `MGET`：非 Cluster 或单槽单次发送，跨槽按槽位分组并发并按输入顺序还原结果。
pub async fn mget_values<C, K, V>(client: &C, keys: &[K]) -> Result<Vec<Option<V>>, Error>
where
    C: ClientLike + KeysInterface + Clone + Send + Sync + 'static,
    K: AsRef<str>,
    V: FromValue + Send + 'static,
{
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    if keys.len() == 1 {
        let value: Option<V> = client.get(keys[0].as_ref()).await?;
        return Ok(vec![value]);
    }
    if !client.is_clustered() {
        let owned: Vec<String> = keys.iter().map(|key| key.as_ref().to_owned()).collect();
        return mget_same_batch(client, owned).await;
    }

    let groups = group_keys_by_slot(keys);
    if groups.len() == 1 {
        let owned: Vec<String> = keys.iter().map(|key| key.as_ref().to_owned()).collect();
        return mget_same_batch(client, owned).await;
    }

    let mut results: Vec<Option<Option<V>>> = (0..keys.len()).map(|_| None).collect();
    let mut join_set: JoinSet<MgetBatch<V>> = JoinSet::new();

    for indices in groups.into_values() {
        if join_set.len() >= MAX_CONCURRENT_SLOT_BATCHES {
            collect_mget_batch(&mut join_set, &mut results).await?;
        }
        let batch_keys: Vec<String> = indices
            .iter()
            .map(|&index| keys[index].as_ref().to_owned())
            .collect();
        let client = client.clone();
        join_set.spawn(async move {
            let values = mget_same_batch::<C, V>(&client, batch_keys).await?;
            Ok((indices, values))
        });
    }
    while !join_set.is_empty() {
        collect_mget_batch(&mut join_set, &mut results).await?;
    }

    Ok(results.into_iter().map(Option::flatten).collect())
}

/// Cluster 安全的批量 `DEL`：非 Cluster 或单槽单次发送，跨槽按槽位分组并发并累计返回删除总数。
pub async fn del_keys<C, K>(client: &C, keys: &[K]) -> Result<u64, Error>
where
    C: ClientLike + KeysInterface + Clone + Send + Sync + 'static,
    K: AsRef<str>,
{
    if keys.is_empty() {
        return Ok(0);
    }
    if keys.len() == 1 {
        let deleted: i64 = client.del(keys[0].as_ref()).await?;
        return Ok(u64::try_from(deleted).unwrap_or(0));
    }
    if !client.is_clustered() {
        let owned: Vec<String> = keys.iter().map(|key| key.as_ref().to_owned()).collect();
        let deleted: i64 = client.del(owned).await?;
        return Ok(u64::try_from(deleted).unwrap_or(0));
    }

    let groups = group_keys_by_slot(keys);
    if groups.len() == 1 {
        let owned: Vec<String> = keys.iter().map(|key| key.as_ref().to_owned()).collect();
        let deleted: i64 = client.del(owned).await?;
        return Ok(u64::try_from(deleted).unwrap_or(0));
    }

    let mut total: u64 = 0;
    let mut join_set: JoinSet<Result<u64, Error>> = JoinSet::new();

    for indices in groups.into_values() {
        if join_set.len() >= MAX_CONCURRENT_SLOT_BATCHES {
            total = total.saturating_add(collect_del_batch(&mut join_set).await?);
        }
        let batch_keys: Vec<String> = indices
            .iter()
            .map(|&index| keys[index].as_ref().to_owned())
            .collect();
        let client = client.clone();
        join_set.spawn(async move {
            let deleted: i64 = if batch_keys.len() == 1 {
                client.del(batch_keys[0].as_str()).await?
            } else {
                client.del(batch_keys).await?
            };
            Ok(u64::try_from(deleted).unwrap_or(0))
        });
    }
    while !join_set.is_empty() {
        total = total.saturating_add(collect_del_batch(&mut join_set).await?);
    }

    Ok(total)
}

async fn mget_same_batch<C, V>(client: &C, keys: Vec<String>) -> Result<Vec<Option<V>>, Error>
where
    C: KeysInterface + Sync,
    V: FromValue,
{
    let expected = keys.len();
    if expected == 0 {
        return Ok(Vec::new());
    }
    if expected == 1 {
        let value: Option<V> = client.get(keys[0].as_str()).await?;
        return Ok(vec![value]);
    }
    // 显式按 `Value::Array` 逐项解码，避开 Fred `Vec<Option<V>>` 对单值或二进制回包的隐式拆包陷阱。
    let raw: Value = client.mget(keys).await?;
    let Value::Array(items) = raw else {
        return Err(Error::new(
            ErrorKind::Protocol,
            "MGET returned a non-array response",
        ));
    };
    if items.len() != expected {
        return Err(Error::new(
            ErrorKind::Protocol,
            format!(
                "MGET reply length mismatch: expected {expected}, got {}",
                items.len()
            ),
        ));
    }
    items.into_iter().map(Option::<V>::from_value).collect()
}

async fn collect_mget_batch<V: 'static>(
    join_set: &mut JoinSet<MgetBatch<V>>,
    results: &mut [Option<Option<V>>],
) -> Result<(), Error> {
    let Some(joined) = join_set.join_next().await else {
        return Ok(());
    };
    let batch = match joined {
        Ok(Ok(batch)) => batch,
        Ok(Err(error)) => {
            join_set.abort_all();
            return Err(error);
        }
        Err(error) => {
            join_set.abort_all();
            return Err(Error::new(
                ErrorKind::Canceled,
                format!("cluster mget batch task failed: {error}"),
            ));
        }
    };
    for (index, value) in batch.0.into_iter().zip(batch.1) {
        results[index] = Some(value);
    }
    Ok(())
}

async fn collect_del_batch(join_set: &mut JoinSet<Result<u64, Error>>) -> Result<u64, Error> {
    let Some(joined) = join_set.join_next().await else {
        return Ok(0);
    };
    match joined {
        Ok(Ok(deleted)) => Ok(deleted),
        Ok(Err(error)) => {
            join_set.abort_all();
            Err(error)
        }
        Err(error) => {
            join_set.abort_all();
            Err(Error::new(
                ErrorKind::Canceled,
                format!("cluster del batch task failed: {error}"),
            ))
        }
    }
}
