//! 经 `ResourceContract` 驱动 `SeaOrmStore`：页面骨架调用的 records、find、create、update、delete
//! 在真实库上保持租户条件，提交面只收表单字段，记录身份与 `record_key` 一致。

use super::*;
use crate::{ResourceAccess, ResourceContract, ResourceErrorKind, ResourceFuture};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{RecordSource, Table, TableQuery, TableState};
use kxed_livecell_sdui::{TextColumn, TextInput};
use serde_json::Value;

#[derive(Clone)]
struct Notes(SeaOrmStore<note::Entity>);

impl ResourceContract for Notes {
    type Record = note::Model;
    type Id = RecordKey<i64>;

    fn label() -> String {
        "Note".to_string()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("displayName"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("displayName").required())
            .component(TextInput::make("score"))
    }

    fn record_value(record: &note::Model) -> Value {
        json!({"id": record.id, "displayName": record.display_name, "score": record.score})
    }

    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        _id: Option<&'a Self::Id>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async move {
            if viewer.tenant().is_some() {
                Ok(ResourceAccess::all())
            } else {
                Err(ResourceError::denied("Tenant required"))
            }
        })
    }

    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        self.0.records(viewer)
    }

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a Self::Id) -> ResourceFuture<'a, note::Model> {
        Box::pin(async move { self.0.find(viewer, id.0).await.map_err(Into::into) })
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, Self::Id> {
        Box::pin(async move { self.0.create(viewer, data).await.map_err(Into::into) })
    }

    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a Self::Id,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.0.update(viewer, id.0, data).await.map_err(Into::into) })
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a Self::Id) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.0.delete(viewer, id.0).await.map_err(Into::into) })
    }
}

async fn total(resource: &Notes, viewer: &Viewer) -> u64 {
    resource
        .records(viewer)
        .load(&TableQuery::new())
        .await
        .unwrap()
        .total()
        .unwrap()
}

pub(super) async fn contract_crud(db: &DatabaseConnection) {
    let resource = Notes(notes(db.clone(), Arc::new(AtomicBool::new(true))));
    let (alpha, beta) = (viewer("resource-alpha"), viewer("resource-beta"));
    let submitted = json!({"displayName": "Through contract", "score": 3, "tenantId": "resource-beta", "secret": "forged"});
    let posted = Notes::dehydrator().apply(&submitted);
    assert_eq!(
        posted,
        json!({"displayName": "Through contract", "score": 3})
    );
    let id = resource.create(&alpha, &posted).await.unwrap();
    let found = resource.find(&alpha, &id).await.unwrap();
    assert_eq!(
        (found.tenant_id.as_str(), found.secret.as_str()),
        ("resource-alpha", "server-only")
    );
    assert_eq!(Notes::record_id(&found), id);
    assert_eq!(id.to_string().parse::<RecordKey<i64>>().unwrap(), id);

    resource
        .update(&alpha, &id, &json!({"displayName": "Renamed", "score": 4}))
        .await
        .unwrap();
    assert_eq!(
        Notes::record_value(&resource.find(&alpha, &id).await.unwrap())["displayName"],
        "Renamed"
    );
    assert_eq!(total(&resource, &alpha).await, 1);
    assert_eq!(total(&resource, &beta).await, 0);

    for refused in [
        resource.find(&beta, &id).await.map(drop).unwrap_err(),
        resource
            .update(&beta, &id, &json!({"displayName": "Stolen"}))
            .await
            .unwrap_err(),
        resource.delete(&beta, &id).await.unwrap_err(),
    ] {
        assert_eq!(refused.kind(), ResourceErrorKind::NotFound);
    }
    let invalid = resource
        .update(&alpha, &id, &json!({"score": "four"}))
        .await
        .unwrap_err();
    assert_eq!(invalid.kind(), ResourceErrorKind::Invalid);

    resource.delete(&alpha, &id).await.unwrap();
    assert_eq!(
        resource
            .find(&alpha, &id)
            .await
            .map(drop)
            .unwrap_err()
            .kind(),
        ResourceErrorKind::NotFound
    );
    assert_eq!(total(&resource, &alpha).await, 0);
}
