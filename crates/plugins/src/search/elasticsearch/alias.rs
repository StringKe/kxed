use super::Cluster;
use crate::search::http::Reply;
use crate::search::SearchError;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashMap;

impl Cluster {
    /// 读取别名当前指向后通过单次 `_aliases` 请求原子执行 remove 与 add；切换前被并发修改时 remove 失败并整体回滚。
    /// 若别名同名位置存在具体索引，则在同一请求中通过 `remove_index` 移除并返回该名称。
    pub(crate) async fn swap_alias(
        &self,
        alias: &str,
        new_physical: &str,
    ) -> Result<Option<String>, SearchError> {
        let alias_name = self.physical(alias)?;
        let target = self.physical(new_physical)?;
        self.require(new_physical, &target).await?;
        let path = format!("_alias/{alias_name}");
        let reply = self
            .http
            .json::<Value, HashMap<String, Value>>(Method::GET, &path, None, "get alias")
            .await?;
        let mut current: Vec<String> = match reply {
            Reply::NotFound => Vec::new(),
            other => other.ok(&self.http, "get alias")?.into_keys().collect(),
        };
        current.sort();
        let aliased = !current.is_empty();
        current.retain(|index| *index != target);
        let mut actions: Vec<Value> = current
            .iter()
            .map(|index| json!({"remove": {"index": index, "alias": alias_name}}))
            .collect();
        if !aliased && self.concrete(&alias_name).await? {
            actions.push(json!({"remove_index": {"index": alias_name}}));
            current.push(alias_name.clone());
        }
        actions.push(json!({"add": {"index": target, "alias": alias_name}}));
        let body = json!({ "actions": actions });
        let reply = self
            .http
            .json::<Value, Value>(Method::POST, "_aliases", Some(&body), "swap alias")
            .await?;
        reply.ok(&self.http, "swap alias")?;
        self.remember(&alias_name);
        Ok(current.first().map(|index| self.logical(index)))
    }

    /// 别名指向多个索引时取字典序最小的一项，与 `swap_alias` 返回值口径一致。
    pub(crate) async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        let alias_name = self.physical(alias)?;
        let path = format!("_alias/{alias_name}");
        let reply = self
            .http
            .json::<Value, HashMap<String, Value>>(Method::GET, &path, None, "get alias")
            .await?;
        let mut current: Vec<String> = match reply {
            Reply::NotFound => Vec::new(),
            other => other.ok(&self.http, "get alias")?.into_keys().collect(),
        };
        current.sort();
        if let Some(first) = current.first() {
            return Ok(Some(self.logical(first)));
        }
        let concrete = self.concrete(&alias_name).await?;
        Ok(concrete.then(|| alias.to_owned()))
    }

    async fn concrete(&self, physical: &str) -> Result<bool, SearchError> {
        let reply = self
            .http
            .json::<Value, Value>(Method::HEAD, physical, None, "index exists")
            .await?;
        match reply {
            Reply::NotFound => Ok(false),
            other => other.ok(&self.http, "index exists").map(|_| true),
        }
    }
}
