use crate::auth::engine::{CedarAuthorizer, MemoryEntityStore};
use kxed_core::auth::SchemaRegistry;
use std::sync::Arc;

/// 内存存储的读取立刻就绪，剩下的只有编译：第一次 poll 必须把线程让出来，而不是算完才返回。
#[tokio::test]
async fn reloading_policies_does_not_compile_on_the_async_thread() {
    let store = Arc::new(MemoryEntityStore::new());
    let authorizer = CedarAuthorizer::build(&SchemaRegistry::new(), "", store).unwrap();
    let mut reload = std::pin::pin!(authorizer.reload_from_store());
    assert!(futures_util::poll!(reload.as_mut()).is_pending());
    reload.await.unwrap();
}
