use super::{filter, missing_index, TypesenseEngine, ID_FIELD};
use crate::http::Reply;
use crate::log_gate::LogGate;
use crate::{FieldType, FilterValue, IndexOp, IndexSchema, IndexWriter, OpOutcome, SearchError};
use reqwest::{header, Method, StatusCode};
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
}

impl IndexWriter for TypesenseEngine {
    /// 同名 collection 优先于别名解析，别名存在时再建会遮蔽它，所以别名名已存在时直接返回。
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let name = self.name(schema.index());
        if super::alias::aliased(self, &name).await?.is_some() {
            return Ok(());
        }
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

    /// 导入与删除两个请求合计以 `timeout` 为界，与同步配置校验的单次写入期限一致。
    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOp>,
    ) -> Result<Vec<OpOutcome>, SearchError> {
        let name = self.name(index);
        tokio::time::timeout(self.timeout, write_ops(self, &name, ops))
            .await
            .unwrap_or(Err(SearchError::Unavailable))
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

    async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        let target = super::alias::alias_target(self, &self.name(alias)).await?;
        Ok(target.map(|name| self.logical(name)))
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
        settle_imports(&mut outcomes, &upsert_positions, &results)?;
    }
    if !delete_ids.is_empty() {
        delete_by_ids(engine, index, &delete_ids).await?;
    }
    Ok(outcomes)
}

/// 结果行与提交的文档逐一对应；行数不符时无法知道哪些文档落了地，整批按失败返回，relay 不结算这批 outbox。
fn settle_imports(
    outcomes: &mut [OpOutcome],
    positions: &[usize],
    results: &[ImportResult],
) -> Result<(), SearchError> {
    if results.len() != positions.len() {
        return Err(SearchError::Engine(format!(
            "typesense import returned {} results for {} documents",
            results.len(),
            positions.len()
        )));
    }
    for (position, result) in positions.iter().zip(results) {
        outcomes[*position] = if result.success {
            OpOutcome::Applied
        } else {
            OpOutcome::Failed("typesense import rejected the document".to_owned())
        };
    }
    Ok(())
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
        static GATE: LogGate = LogGate::new();
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(
                engine = "typesense",
                operation = "upsert_batch",
                timeout = error.is_timeout(),
                connect = error.is_connect(),
                suppressed,
                "search engine request failed"
            );
        }
        SearchError::Unavailable
    })?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|_| SearchError::Unavailable)?;
    // collection 缺失出现在重建切换的缺口期或被外部删除之后，relay 重新 ensure 或等别名建好即可恢复，不消耗 attempts。
    if status == StatusCode::NOT_FOUND || super::out_of_resource(status, &text) {
        return Err(SearchError::Unavailable);
    }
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
    match engine.http.raw::<Value>(builder, "delete_batch").await? {
        Reply::NotFound => Err(SearchError::Unavailable),
        reply => reply.ok(&engine.http, "delete_batch").map(|_| ()),
    }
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

#[cfg(test)]
mod tests {
    use super::{settle_imports, ImportResult};
    use crate::{OpOutcome, SearchError};

    #[test]
    fn import_results_must_cover_every_submitted_document() {
        let mut outcomes = vec![OpOutcome::Applied; 3];
        let short = [ImportResult { success: true }];
        assert!(matches!(
            settle_imports(&mut outcomes, &[0, 2], &short),
            Err(SearchError::Engine(_))
        ));
        let full = [
            ImportResult { success: true },
            ImportResult { success: false },
        ];
        settle_imports(&mut outcomes, &[0, 2], &full).unwrap();
        assert_eq!(outcomes[0], OpOutcome::Applied);
        assert!(matches!(outcomes[2], OpOutcome::Failed(_)));
    }
}
