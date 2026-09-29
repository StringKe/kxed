use super::{filter, missing_index, TypesenseEngine, ID_FIELD};
use crate::http::Reply;
use crate::{FieldType, FilterValue, IndexOp, IndexSchema, IndexWriter, OpOutcome, SearchError};
use reqwest::{header, Method};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize)]
struct FieldSchema<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    facet: bool,
    sort: bool,
    optional: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    locale: &'a str,
}

#[derive(Serialize)]
struct CreateCollection<'a> {
    name: &'a str,
    fields: Vec<FieldSchema<'a>>,
}

#[derive(Deserialize)]
struct ImportResult {
    success: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct AliasInfo {
    collection_name: String,
}

impl IndexWriter for TypesenseEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let name = self.name(schema.index());
        let create = CreateCollection {
            name: &name,
            fields: fields_of(schema, &self.locale)?,
        };
        let reply = self
            .call::<_, Value>(Method::POST, "collections", Some(&create), "ensure_index")
            .await?;
        match reply {
            Reply::Conflict => Ok(()),
            other => other.ok(&self.http, "ensure_index").map(|_| ()),
        }
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OpOutcome, SearchError> {
        let ops = vec![IndexOp::Upsert {
            key: key.to_owned(),
            version,
            document,
        }];
        let mut outcomes = write_ops(self, &self.name(index), ops).await?;
        Ok(outcomes.pop().unwrap_or(OpOutcome::Applied))
    }

    async fn delete(&self, index: &str, key: &str, version: u64) -> Result<OpOutcome, SearchError> {
        let ops = vec![IndexOp::Delete {
            key: key.to_owned(),
            version,
        }];
        let mut outcomes = write_ops(self, &self.name(index), ops).await?;
        Ok(outcomes.pop().unwrap_or(OpOutcome::Applied))
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOp>,
    ) -> Result<Vec<OpOutcome>, SearchError> {
        write_ops(self, &self.name(index), ops).await
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        let path = format!("collections/{}", self.name(index));
        let reply = self
            .call::<(), Value>(Method::GET, &path, None, "flush")
            .await?;
        match reply {
            Reply::NotFound => Err(missing_index(index)),
            other => other.ok(&self.http, "flush").map(|_| ()),
        }
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        self.delete_index(index).await
    }

    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        TypesenseEngine::swap_alias(self, alias, physical).await
    }
}

/// Typesense 的写入是同步的：导入与删除请求返回时改动已生效，不需要像 Meilisearch 那样轮询 task。
async fn write_ops(
    engine: &TypesenseEngine,
    index: &str,
    ops: Vec<IndexOp>,
) -> Result<Vec<OpOutcome>, SearchError> {
    let mut outcomes = vec![OpOutcome::Applied; ops.len()];
    let mut upsert_positions = Vec::new();
    let mut upsert_lines = Vec::new();
    let mut delete_ids = Vec::new();
    for (position, op) in ops.into_iter().enumerate() {
        match op {
            IndexOp::Upsert { key, document, .. } => match document {
                Value::Object(mut object) => {
                    object.insert(ID_FIELD.to_owned(), Value::String(key));
                    upsert_positions.push(position);
                    upsert_lines.push(Value::Object(object).to_string());
                }
                _ => {
                    outcomes[position] =
                        OpOutcome::Failed("a document must be a JSON object".to_owned());
                }
            },
            IndexOp::Delete { key, .. } => delete_ids.push(key),
        }
    }
    if !upsert_lines.is_empty() {
        let results = import(engine, index, upsert_lines.join("\n")).await?;
        for (position, result) in upsert_positions.into_iter().zip(results) {
            outcomes[position] = if result.success {
                OpOutcome::Applied
            } else {
                OpOutcome::Failed(result.error.unwrap_or_else(|| "import failed".to_owned()))
            };
        }
    }
    if !delete_ids.is_empty() {
        delete_by_ids(engine, index, &delete_ids).await?;
    }
    Ok(outcomes)
}

/// 导入端点固定返回 200，逐行 JSONL 结果对应提交顺序；响应不是单个 JSON 值，
/// 绕过 `HttpClient::json`/`raw` 的整体解析，直接发送并按行反序列化。
async fn import(
    engine: &TypesenseEngine,
    index: &str,
    ndjson: String,
) -> Result<Vec<ImportResult>, SearchError> {
    let path = format!("collections/{index}/documents/import");
    let builder = engine
        .request(Method::POST, &path)?
        .query(&[("action", "upsert")])
        .header(header::CONTENT_TYPE, "text/plain")
        .body(ndjson);
    let response = builder.send().await.map_err(|error| {
        tracing::warn!(
            engine = "typesense",
            operation = "upsert_batch",
            timeout = error.is_timeout(),
            connect = error.is_connect(),
            "search engine request failed"
        );
        SearchError::Unavailable
    })?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|_| SearchError::Unavailable)?;
    if !status.is_success() {
        return Err(engine.http.status_error("upsert_batch", status));
    }
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str::<ImportResult>(line).map_err(|_| {
                SearchError::Engine("typesense import returned a malformed result line".to_owned())
            })
        })
        .collect()
}

/// 删除一个不存在的 id 不算失败：与 `MemoryEngine` 对缺失 key 的墓碑写入语义一致。
async fn delete_by_ids(
    engine: &TypesenseEngine,
    index: &str,
    ids: &[String],
) -> Result<(), SearchError> {
    let items = ids
        .iter()
        .map(|id| filter::literal(&FilterValue::Text(id.clone())))
        .collect::<Result<Vec<_>, _>>()?;
    let filter_by = format!("{ID_FIELD}:=[{}]", items.join(","));
    let path = format!("collections/{index}/documents");
    let builder = engine
        .request(Method::DELETE, &path)?
        .query(&[("filter_by", filter_by)]);
    let reply = engine.http.raw::<Value>(builder, "delete_batch").await?;
    reply.ok(&engine.http, "delete_batch").map(|_| ())
}

/// 删除一个 collection；不存在时视为已完成。主要给测试清理和重建物理索引用。
pub(super) async fn delete_index(engine: &TypesenseEngine, index: &str) -> Result<(), SearchError> {
    let reply = engine
        .call::<(), Value>(
            Method::DELETE,
            &format!("collections/{index}"),
            None,
            "delete_index",
        )
        .await?;
    match reply {
        Reply::NotFound => Ok(()),
        other => other.ok(&engine.http, "delete_index").map(|_| ()),
    }
}

pub(super) async fn swap_alias(
    engine: &TypesenseEngine,
    alias: &str,
    new_physical: &str,
) -> Result<Option<String>, SearchError> {
    let probe = engine
        .call::<(), AliasInfo>(Method::GET, &format!("aliases/{alias}"), None, "swap_alias")
        .await?;
    let mut previous = match probe {
        Reply::NotFound => None,
        other => Some(other.ok(&engine.http, "swap_alias")?.collection_name),
    };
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

/// Typesense 的 `auto` 字段不能排序，排序与聚合字段必须用 `IndexSchema::types` 声明类型；
/// 可搜索字段按字符串建并带 `locale`，其余字段未声明时用 `auto`。末尾的通配字段兜底 schema 未列出的键。
fn fields_of<'a>(
    schema: &'a IndexSchema,
    locale: &'a str,
) -> Result<Vec<FieldSchema<'a>>, SearchError> {
    let mut names: Vec<&str> = schema
        .searchable_fields()
        .iter()
        .chain(schema.filterable_fields())
        .chain(schema.sortable_fields())
        .chain(schema.aggregatable_fields())
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut fields = Vec::with_capacity(names.len() + 1);
    for name in names {
        let sort = schema.is_sortable(name) || schema.is_aggregatable(name);
        let searchable = schema.searchable_fields().iter().any(|field| field == name);
        let kind = match schema.field_type(name) {
            Some(FieldType::Text | FieldType::Timestamp) => "string",
            Some(FieldType::Int) => "int64",
            Some(FieldType::Float) => "float",
            Some(FieldType::Bool) => "bool",
            None if searchable => "string",
            None if sort => {
                return Err(SearchError::invalid(format!(
                    "field {name} needs a type for Typesense sorting; declare it with IndexSchema::types"
                )))
            }
            None => "auto",
        };
        fields.push(FieldSchema {
            name,
            kind,
            facet: schema.is_filterable(name) || schema.is_aggregatable(name),
            sort,
            optional: true,
            locale: if searchable && kind == "string" {
                locale
            } else {
                ""
            },
        });
    }
    fields.push(FieldSchema {
        name: ".*",
        kind: "auto",
        facet: false,
        sort: false,
        optional: true,
        locale: "",
    });
    Ok(fields)
}
