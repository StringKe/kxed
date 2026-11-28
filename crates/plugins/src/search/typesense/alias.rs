use super::write::delete_index;
use super::TypesenseEngine;
use crate::search::http::Reply;
use crate::search::SearchError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;
use std::time::{Duration, Instant};

/// 删除同名 collection 之后、别名建好之前，检索与写入都找不到索引；这段缺口内对不可达的 PUT 持续重试。
const GAP_RETRY: Duration = Duration::from_secs(30);
const GAP_MAX_PAUSE: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct AliasInfo {
    collection_name: String,
}

/// 别名已指向 `new_physical` 时返回 `None`，避免重试时将当前对外服务的集合当作待回收集合返回。
pub(super) async fn swap_alias(
    engine: &TypesenseEngine,
    alias: &str,
    new_physical: &str,
) -> Result<Option<String>, SearchError> {
    let mut previous = aliased(engine, alias).await?;
    if previous.as_deref() == Some(new_physical) {
        return Ok(None);
    }
    let concrete = previous.is_none() && collection_exists(engine, alias).await?;
    if concrete {
        delete_index(engine, alias).await?;
        previous = Some(alias.to_owned());
    }
    let deadline = Instant::now() + GAP_RETRY;
    let mut pause = Duration::from_millis(100);
    loop {
        match point(engine, alias, new_physical).await {
            Err(SearchError::Unavailable) if concrete && Instant::now() + pause < deadline => {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(GAP_MAX_PAUSE);
            }
            result => return result.map(|()| previous),
        }
    }
}

async fn point(
    engine: &TypesenseEngine,
    alias: &str,
    new_physical: &str,
) -> Result<(), SearchError> {
    let body = serde_json::json!({ "collection_name": new_physical });
    let reply = engine
        .call::<_, AliasInfo>(
            Method::PUT,
            &format!("aliases/{alias}"),
            Some(&body),
            "swap_alias",
        )
        .await?;
    reply.ok(&engine.http, "swap_alias").map(|_| ())
}

pub(super) async fn alias_target(
    engine: &TypesenseEngine,
    alias: &str,
) -> Result<Option<String>, SearchError> {
    if let Some(target) = aliased(engine, alias).await? {
        return Ok(Some(target));
    }
    let concrete = collection_exists(engine, alias).await?;
    Ok(concrete.then(|| alias.to_owned()))
}

pub(super) async fn aliased(
    engine: &TypesenseEngine,
    alias: &str,
) -> Result<Option<String>, SearchError> {
    let probe = engine
        .call::<(), AliasInfo>(Method::GET, &format!("aliases/{alias}"), None, "swap_alias")
        .await?;
    match probe {
        Reply::NotFound => Ok(None),
        other => Ok(Some(other.ok(&engine.http, "swap_alias")?.collection_name)),
    }
}

async fn collection_exists(engine: &TypesenseEngine, name: &str) -> Result<bool, SearchError> {
    let reply = engine
        .call::<(), Value>(
            Method::GET,
            &format!("collections/{name}"),
            None,
            "swap_alias",
        )
        .await?;
    match reply {
        Reply::NotFound => Ok(false),
        other => other.ok(&engine.http, "swap_alias").map(|_| true),
    }
}
