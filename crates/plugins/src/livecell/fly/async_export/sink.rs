use super::AsyncExportJob;
use kxed_livecell::sdui::ComponentFuture;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// 导出对象写入后的定位信息与下载入口。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredExport {
    pub object_key: String,
    pub download_url: String,
    pub byte_len: usize,
}

/// 异步导出产物存储接口（可对接对象存储或内存测试存储）。
pub trait AsyncExportSink: Send + Sync + 'static {
    fn store<'a>(
        &'a self,
        job: &'a AsyncExportJob,
        content_type: &'a str,
        bytes: Vec<u8>,
    ) -> ComponentFuture<'a, Result<StoredExport, String>>;
}

type StoredObject = (String, Vec<u8>);

/// 内存对象存储实现：用于本地开发与测试验证异步导出产物与下载链接。
#[derive(Clone)]
pub struct MemoryExportSink {
    base_url: String,
    objects: Arc<Mutex<BTreeMap<String, StoredObject>>>,
}

impl MemoryExportSink {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            objects: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn get(&self, object_key: &str) -> Option<(String, Vec<u8>)> {
        self.objects
            .lock()
            .expect("memory export sink lock poisoned")
            .get(object_key)
            .cloned()
    }
}

impl AsyncExportSink for MemoryExportSink {
    fn store<'a>(
        &'a self,
        job: &'a AsyncExportJob,
        content_type: &'a str,
        bytes: Vec<u8>,
    ) -> ComponentFuture<'a, Result<StoredExport, String>> {
        let content_type = content_type.to_owned();
        Box::pin(async move {
            let object_key = format!("exports/{}/{}", job.job_id, job.filename);
            let byte_len = bytes.len();
            self.objects
                .lock()
                .expect("memory export sink lock poisoned")
                .insert(object_key.clone(), (content_type, bytes));
            let download_url = format!("{}/{}/{}", self.base_url, job.job_id, job.filename);
            Ok(StoredExport {
                object_key,
                download_url,
                byte_len,
            })
        })
    }
}
