//! session backend 读回的记录字节。共享存储可能被外部进程或不可信输入写入损坏字节，解码失败或超限的记录必须按不存在处理并删除，不得令 `load` 报错；合法记录重新保存后读回保持一致。

use kxed_plugins::session::tower_sessions::cookie::time::{Duration, OffsetDateTime};
use kxed_plugins::session::tower_sessions::session::{Id, Record};
use kxed_plugins::session::tower_sessions::session_store::Result;
use kxed_plugins::session::{
    LoadedRecord, SessionBackend, SessionKey, SessionRecords, SessionStore, StoredRecord,
    AUTHENTICATED_KEY,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::runtime::Runtime;

const ID: Id = Id(7);

/// 单条记录的内存 backend，测试方直接读写其中的字节。
#[derive(Clone, Debug, Default)]
struct Slot(Arc<Mutex<Option<Vec<u8>>>>);

impl Slot {
    fn holding(bytes: &[u8]) -> Self {
        Self(Arc::new(Mutex::new(Some(bytes.to_vec()))))
    }

    fn bytes(&self) -> MutexGuard<'_, Option<Vec<u8>>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SessionBackend for Slot {
    async fn create(&self, _key: SessionKey, record: &StoredRecord) -> Result<bool> {
        let mut bytes = self.bytes();
        if bytes.is_some() {
            return Ok(false);
        }
        *bytes = Some(record.bytes.clone());
        Ok(true)
    }

    async fn save(&self, _key: SessionKey, record: &StoredRecord) -> Result<()> {
        *self.bytes() = Some(record.bytes.clone());
        Ok(())
    }

    async fn load(&self, _key: SessionKey, max_bytes: usize) -> Result<LoadedRecord> {
        Ok(match self.bytes().clone() {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes),
        })
    }

    async fn delete(&self, _key: SessionKey) -> Result<()> {
        *self.bytes() = None;
        Ok(())
    }
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("fuzz runtime")
    })
}

/// 保存后读回；记录超过大小上限时保存被拒绝，返回 `None`。
async fn resave(store: &SessionRecords, record: &Record) -> Option<Record> {
    store.save(record).await.ok()?;
    let again = store
        .load(&ID)
        .await
        .expect("a saved record loads")
        .expect("a saved record decodes");
    Some(again)
}

async fn load_and_resave(data: &[u8]) -> bool {
    let slot = Slot::holding(data);
    let store = SessionRecords::new(slot.clone());
    let loaded = store
        .load(&ID)
        .await
        .expect("stored bytes never fail the load");
    let Some(record) = loaded else {
        assert!(
            slot.bytes().is_none(),
            "an undecodable or oversized record is deleted"
        );
        return false;
    };
    assert_eq!(record.id, ID, "the cookie id wins over the stored id");
    assert_eq!(
        slot.bytes().as_deref(),
        Some(data),
        "a decoded record is left in place"
    );
    let Some(again) = resave(&store, &record).await else {
        return true;
    };
    assert_eq!(again.data, record.data);
    assert!(
        again.expiry_date <= record.expiry_date,
        "saving never extends the expiry"
    );
    // data 是 HashMap，两次编码的键序不同，只能比较解码结果。
    let stable = resave(&store, &again)
        .await
        .expect("a re-encoded record fits again");
    assert_eq!(stable, again, "re-encoding is a fixed point");
    true
}

/// 输入是 backend 返回的原始字节；默认上限 16384 bytes，`max-len` 留出超限路径。
pub fn session_record(data: &[u8]) -> bool {
    runtime().block_on(load_and_resave(data))
}

pub(crate) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    runtime().block_on(async {
        let mut seeds = Vec::new();
        for authenticated in [false, true] {
            let mut data = HashMap::new();
            let cart = serde_json::json!({"items": [1, 2.5], "note": "x\u{4e2d}"});
            data.insert("cart".to_string(), cart);
            if authenticated {
                data.insert(AUTHENTICATED_KEY.to_string(), serde_json::Value::Bool(true));
            }
            let record = Record {
                id: ID,
                data,
                expiry_date: OffsetDateTime::now_utc() + Duration::days(14),
            };
            let slot = Slot::default();
            let store = SessionRecords::new(slot.clone());
            store.save(&record).await.expect("seed record fits");
            seeds.push(("session_record", slot.bytes().clone().expect("seed stored")));
        }
        seeds
    })
}
