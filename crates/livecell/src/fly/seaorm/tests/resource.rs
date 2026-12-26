//! 经 `ResourceContract` 驱动 `SeaOrmStore`：页面骨架调用的 records、find、create、update、delete 在真实库上保持租户条件，提交面只收表单字段，记录身份与 `record_key` 一致。

use super::*;
use crate::fly::{ResourceAccess, ResourceContract, ResourceErrorKind};
use crate::sdui::TextInput;
use crate::sdui::schema::Schema;
use crate::sdui::table::{SharedRecordSource, TableQuery};
use serde_json::Value;

#[derive(Clone)]
struct Notes(SeaOrmStore<note::Entity>);

impl ResourceContract for Notes {
    type Record = note::Model;
    type Id = RecordKey<i64>;

    fn label() -> String {
        "Note".to_string()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("displayName").required())
            .component(TextInput::make("score"))
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        if viewer.tenant().is_some() {
            Ok(ResourceAccess::all())
        } else {
            Err(ResourceError::denied("Tenant required"))
        }
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        self.0.records(viewer)
    }

    async fn find(&self, viewer: &Viewer, id: &Self::Id) -> Result<note::Model, ResourceError> {
        self.0
            .find(viewer, id.0)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        Ok(self.0.create(viewer, data).await?)
    }

    async fn update(
        &self,
        viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(self.0.update(viewer, id.0, data).await?)
    }

    async fn delete(&self, viewer: &Viewer, id: &Self::Id) -> Result<(), ResourceError> {
        Ok(self.0.delete(viewer, id.0).await?)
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
    let posted = resource
        .dehydrator_for(crate::fly::FormScope::Create)
        .apply(&submitted);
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
    assert_eq!(
        Notes::record_value(&found),
        json!({"id": found.id, "displayName": "Through contract", "score": 3})
    );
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
