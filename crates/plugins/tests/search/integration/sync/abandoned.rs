//! reindex 读到进行中的重建之后、导入重读进度之前，运维放弃了这次重建。

use crate::sync::rebuild::{start_rebuild, TARGET};
use crate::sync::support::Item;
use kxed_plugins::seaorm::sea_orm::{EntityTrait, Select};
use kxed_plugins::search::sync::{ImportState, ReindexOptions};
use kxed_plugins::search::{IndexSchema, SearchError, Searchable};
use serde_json::{json, Value};
use std::sync::{Mutex, PoisonError};
use tokio::runtime::Handle;

mod gated {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_search_sync_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub hidden: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use gated::Entity as Gated;

type Hook = Box<dyn FnOnce() + Send>;

static SCHEMA_HOOK: Mutex<Option<Hook>> = Mutex::new(None);

/// 与 `Item` 同表同索引；`schema()` 先执行一次装好的 hook。
impl Searchable for Gated {
    const INDEX: &'static str = Item::INDEX;
    type Doc = Value;

    fn key(model: &gated::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &gated::Model) -> Option<Value> {
        (!model.hidden).then(|| json!({"id": model.id, "title": model.title}))
    }

    fn schema() -> IndexSchema {
        let hook = SCHEMA_HOOK
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(hook) = hook {
            hook();
        }
        IndexSchema::of::<Gated>(Self::INDEX)
            .searchable(["title"])
            .filterable(["id"])
    }

    fn visible() -> Select<Gated> {
        Gated::find()
    }
}

/// 放弃夹在 reindex 读到进行中的重建与导入重读进度之间：导入不重新登记进度，别名不切换，进度保持 failed。
/// hook 挂在 `M::schema()` 上，依赖导入在重读进度之前调用它。
#[tokio::test(flavor = "multi_thread")]
async fn a_rebuild_abandoned_before_its_import_resumes_is_not_switched() {
    let fixture = crate::sync::support::sqlite().await;
    start_rebuild(&fixture).await;
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    let started_seq = status.import.unwrap().started_seq;
    let operator = fixture.relay();
    let hook: Hook = Box::new(move || {
        let abandon = operator.abandon_rebuild(Item::INDEX);
        let abandoned = tokio::task::block_in_place(|| Handle::current().block_on(abandon));
        assert_eq!(abandoned.unwrap().as_deref(), Some(TARGET));
    });
    *SCHEMA_HOOK.lock().unwrap_or_else(PoisonError::into_inner) = Some(hook);

    let relay = fixture.relay();
    let refused = relay.reindex::<Gated>(ReindexOptions::default()).await;
    assert!(
        matches!(refused, Err(SearchError::Engine(_))),
        "{refused:?}"
    );
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(Item::INDEX)
    );
    assert_eq!(fixture.engine.drops(), [TARGET]);
    assert_eq!(fixture.engine.served(TARGET).await, None);
    let import = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(
        (import.target.as_str(), import.state, import.started_seq),
        (TARGET, ImportState::Failed, started_seq)
    );
}
