use super::{ID_FIELD, TypesenseEngine, filter, missing_index};
use crate::search::http::Reply;
use crate::search::{
    FieldType, IndexOperation, IndexSchema, IndexWriter, OperationOutcome, SearchError,
};
use kxed_core::server_version::Server;
use reqwest::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const ESTIMATED_DOC_BYTES: usize = 128;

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
pub(crate) struct ImportResult {
    success: bool,
}

impl IndexWriter for TypesenseEngine {
    /// 同名 collection 优先于别名解析，别名存在时再建会遮蔽它，所以别名名已存在时直接返回。
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let request = self.request(Method::GET, "debug")?;
        self.http
            .ensure_floor(request, Server::Typesense, &["version"])
            .await?;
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
    ) -> Result<OperationOutcome, SearchError> {
        let ops = vec![IndexOperation::Upsert {
            key: key.to_owned(),
            version,
            document,
        }];
        let mut outcomes = write_ops(self, &self.name(index), ops).await?;
        Ok(outcomes.pop().unwrap_or(OperationOutcome::Applied))
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        let ops = vec![IndexOperation::Delete {
            key: key.to_owned(),
            version,
        }];
        let mut outcomes = write_ops(self, &self.name(index), ops).await?;
        Ok(outcomes.pop().unwrap_or(OperationOutcome::Applied))
    }

    /// 整批导入与删除请求合计以 `timeout` 为界，与同步配置校验的单次写入期限一致。
    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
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
/// 按原始输入顺序分连续段执行 upsert 与 delete，保证同批同 key 的先后顺序语义不被打乱。
async fn write_ops(
    engine: &TypesenseEngine,
    index: &str,
    mut ops: Vec<IndexOperation>,
) -> Result<Vec<OperationOutcome>, SearchError> {
    let mut outcomes = vec![OperationOutcome::Applied; ops.len()];
    let mut offset = 0;
    for segment in ops.chunk_by_mut(|a, b| {
        matches!(a, IndexOperation::Upsert { .. }) == matches!(b, IndexOperation::Upsert { .. })
    }) {
        if matches!(segment[0], IndexOperation::Upsert { .. }) {
            flush_upserts(engine, index, segment, offset, &mut outcomes).await?;
        } else {
            let delete_ids: Vec<&str> = segment
                .iter()
                .filter_map(|op| match op {
                    IndexOperation::Delete { key, .. } => Some(key.as_str()),
                    IndexOperation::Upsert { .. } => None,
                })
                .collect();
            delete_by_ids(engine, index, &delete_ids).await?;
        }
        offset += segment.len();
    }
    Ok(outcomes)
}

async fn flush_upserts(
    engine: &TypesenseEngine,
    index: &str,
    segment: &mut [IndexOperation],
    offset: usize,
    outcomes: &mut [OperationOutcome],
) -> Result<(), SearchError> {
    let mut positions = Vec::with_capacity(segment.len());
    let mut ndjson = Vec::with_capacity(segment.len().saturating_mul(ESTIMATED_DOC_BYTES));
    for (idx, op) in segment.iter_mut().enumerate() {
        let position = offset + idx;
        let IndexOperation::Upsert { key, document, .. } = op else {
            continue;
        };
        let Value::Object(mut object) = std::mem::take(document) else {
            outcomes[position] =
                OperationOutcome::Failed("a document must be a JSON object".to_owned());
            continue;
        };
        object.insert(ID_FIELD.to_owned(), Value::String(std::mem::take(key)));
        if !ndjson.is_empty() {
            ndjson.push(b'\n');
        }
        serde_json::to_writer(&mut ndjson, &object).map_err(|_| {
            SearchError::Engine("failed to serialize typesense document".to_owned())
        })?;
        positions.push(position);
    }
    if !positions.is_empty() {
        let results = import(engine, index, ndjson).await?;
        settle_imports(outcomes, &positions, &results)?;
    }
    Ok(())
}

/// 结果行与提交的文档逐一对应；行数不符时无法知道哪些文档落了地，整批按失败返回，relay 不结算这批 outbox。
pub(crate) fn settle_imports(
    outcomes: &mut [OperationOutcome],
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
            OperationOutcome::Applied
        } else {
            OperationOutcome::Failed("typesense import rejected the document".to_owned())
        };
    }
    Ok(())
}

/// 导入端点固定返回 200，逐行 JSONL 结果对应提交顺序；响应不是单个 JSON 值，不走 `HttpClient::json`/`raw` 的整体解析，取回正文后按行反序列化。
async fn import(
    engine: &TypesenseEngine,
    index: &str,
    ndjson: Vec<u8>,
) -> Result<Vec<ImportResult>, SearchError> {
    let path = format!("collections/{index}/documents/import");
    let builder = engine
        .request(Method::POST, &path)?
        .query(&[("action", "upsert")])
        .header(header::CONTENT_TYPE, "text/plain")
        .body(ndjson);
    let (status, text) = engine.http.text(builder, "upsert_batch").await?;
    // collection 缺失出现在重建切换的缺口期或被外部删除之后，relay 重新 ensure 或等别名建好即可恢复，不消耗 attempts。
    if status == StatusCode::NOT_FOUND || super::out_of_resource(status, &text) {
        return Err(SearchError::Unavailable);
    }
    if !status.is_success() {
        return Err(engine.http.status_error("upsert_batch", status));
    }
    import_results(&text)
}

/// 失败行可能带文档内容，错误只用固定文本。
pub(crate) fn import_results(text: &str) -> Result<Vec<ImportResult>, SearchError> {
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
    ids: &[&str],
) -> Result<(), SearchError> {
    let items = ids
        .iter()
        .map(|id| filter::quote(id))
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

/// Typesense 的 `auto` 字段不能排序，排序与聚合字段必须用 `IndexSchema::types` 声明类型；可搜索字段按字符串建并带 `locale`，其余字段未声明时用 `auto`。末尾的通配字段匹配 schema 未列出的键。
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
                )));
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
