use crate::search::{EngineCapabilities, IndexOperation};

pub(crate) fn key(op: &IndexOperation) -> &str {
    match op {
        IndexOperation::Upsert { key, .. } | IndexOperation::Delete { key, .. } => key,
    }
}

/// 序列化失败的文档按无穷大计，调用方把它当作超限处理。
pub(crate) fn size(op: &IndexOperation) -> u64 {
    match op {
        IndexOperation::Upsert { document, .. } => {
            serde_json::to_vec(document).map_or(u64::MAX, |body| body.len() as u64)
        }
        IndexOperation::Delete { key, .. } => key.len() as u64,
    }
}

/// 按引擎声明的单批文档数与字节数切分；调用方已剔除单个就超过字节上限的项。
pub(crate) fn split<T>(items: Vec<(T, u64)>, capabilities: EngineCapabilities) -> Vec<Vec<T>> {
    let max_docs = usize::try_from(capabilities.max_batch_docs.max(1)).unwrap_or(usize::MAX);
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut bytes = 0_u64;
    for (item, size) in items {
        let full =
            current.len() >= max_docs || bytes.saturating_add(size) > capabilities.max_batch_bytes;
        if !current.is_empty() && full {
            chunks.push(std::mem::take(&mut current));
            bytes = 0;
        }
        bytes = bytes.saturating_add(size);
        current.push(item);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}
