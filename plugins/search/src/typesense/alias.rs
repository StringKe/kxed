use super::write::delete_index;
use super::TypesenseEngine;
use crate::http::Reply;
use crate::SearchError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct AliasInfo {
    collection_name: String,
}

/// 别名已指向 `new_physical` 时返回 `None`：重试时别名指向的就是正在服务的新集合，不能作为旧集合交给调用方删除。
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
    let body = serde_json::json!({ "collection_name": new_physical });
    let reply = engine
        .call::<_, AliasInfo>(
            Method::PUT,
            &format!("aliases/{alias}"),
            Some(&body),
            "swap_alias",
        )
        .await?;
    reply.ok(&engine.http, "swap_alias")?;
    Ok(previous)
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

async fn aliased(engine: &TypesenseEngine, alias: &str) -> Result<Option<String>, SearchError> {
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
