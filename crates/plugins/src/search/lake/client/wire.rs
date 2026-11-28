//! `/v1/query` 的请求与应答 JSON，以及跟随服务端返回的分页 URI 时的路径校验。

use crate::search::SearchError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const PAGE_PREFIX: &str = "/v1/query/";

#[derive(Clone, Serialize)]
pub(super) struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) database: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) role: Option<String>,
    pub(super) settings: BTreeMap<&'static str, String>,
}

#[derive(Serialize)]
pub(super) struct QueryRequest<'a> {
    pub(super) sql: &'a str,
    pub(super) session: &'a Session,
    pub(super) pagination: Pagination,
}

#[derive(Serialize)]
pub(super) struct Pagination {
    pub(super) wait_time_secs: u64,
}

#[derive(Deserialize)]
pub(super) struct QueryResponse {
    #[serde(default)]
    pub(super) node_id: Option<String>,
    #[serde(default)]
    pub(super) schema: Vec<Column>,
    #[serde(default)]
    pub(super) data: Vec<Vec<Option<String>>>,
    #[serde(default)]
    pub(super) state: String,
    #[serde(default)]
    pub(super) error: Option<LakeError>,
    #[serde(default)]
    pub(super) next_uri: Option<String>,
    #[serde(default)]
    pub(super) final_uri: Option<String>,
    #[serde(default)]
    pub(super) kill_uri: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) data_type: String,
}

/// 服务端错误消息可能带 SQL 片段，只取数字错误码。
#[derive(Deserialize)]
pub(super) struct LakeError {
    pub(super) code: u32,
}

#[derive(Deserialize)]
pub(super) struct ErrorBody {
    pub(super) error: LakeError,
}

pub(crate) struct ResultSet {
    pub(crate) columns: Vec<Column>,
    pub(crate) rows: Vec<Vec<Option<String>>>,
}

/// 只跟随本服务的查询路径，拒绝把请求连同认证头带到其他主机。
pub(super) fn page_path(uri: &str) -> Result<&str, SearchError> {
    let valid = uri.starts_with(PAGE_PREFIX)
        && !uri.contains("..")
        && !uri.contains("//")
        && !uri.contains('\\')
        && uri.bytes().all(|byte| byte.is_ascii_graphic());
    if valid {
        Ok(uri)
    } else {
        Err(SearchError::Engine(
            "lake returned an unexpected page URI".to_owned(),
        ))
    }
}
