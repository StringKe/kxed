use kxed_livecell::fly::sdui::{TableQuery, Viewer};
use kxed_livecell::fly::seaorm::{
    sea_orm::{entity::prelude::Uuid, ConnectionTrait, DatabaseConnection, EntityTrait, Schema},
    ColumnRule, DataScope, SeaOrmStore,
};
use kxed_livecell::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceError};
use serde_json::json;
use std::sync::Arc;

const EDITOR: &str = "3f2b8c1e-4d5a-4b6c-8d7e-9f0a1b2c3d4e";

mod entry {
    use kxed_livecell::fly::seaorm::sea_orm::prelude::DateTimeUtc;
    use kxed_livecell::fly::seaorm::sea_orm::{self, entity::prelude::*};
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "audited_entries")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant: String,
        pub title: String,
        pub created_at: DateTimeUtc,
        pub created_by_id: Uuid,
        pub created_by_type: String,
        pub updated_at: DateTimeUtc,
        pub updated_by_id: Uuid,
        pub updated_by_type: String,
        pub deleted_at: Option<DateTimeUtc>,
        pub deleted_by_id: Option<Uuid>,
        pub deleted_by_type: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct FixtureAudit;

impl RecordAudit for FixtureAudit {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError> {
        let (Some(guard), Some(subject)) = (viewer.guard(), viewer.subject()) else {
            return Err(ResourceError::denied("Sign in required"));
        };
        let id = Uuid::try_parse(subject).map_err(|_| ResourceError::failed("Unknown actor"))?;
        Ok(AuditStamp {
            actor_type: guard.into(),
            actor_id: AuditActorId::Uuid(id.into_bytes()),
        })
    }
}

pub async fn verify(db: &DatabaseConnection) {
    db.execute(&Schema::new(db.get_database_backend()).create_table_from_entity(entry::Entity))
        .await
        .unwrap();
    let store = SeaOrmStore::<entry::Entity>::new(
        db.clone(),
        [ColumnRule::new(entry::Column::Title).writable()],
        |viewer| async move {
            let tenant = viewer
                .tenant()
                .ok_or_else(|| ResourceError::denied("Tenant required"))?;
            Ok(DataScope::tenant(entry::Column::Tenant, tenant))
        },
        |record: &entry::Model| json!({"title": record.title}),
    )
    .unwrap();
    let editor = Viewer::authenticated(EDITOR)
        .with_guard("admin")
        .with_tenant("alpha");
    assert!(store
        .create(&editor, &json!({"title":"Unaudited"}))
        .await
        .is_err());
    let store = store.with_audit(Arc::new(FixtureAudit)).unwrap();
    let id = store
        .create(
            &editor,
            &json!({"title":"Audited", "created_by_type":"forged"}),
        )
        .await
        .unwrap()
        .0;
    let created = entry::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created.created_by_id.to_string(), EDITOR);
    assert_eq!(created.created_by_type, "admin");
    assert_eq!(created.updated_at, created.created_at);
    store.delete(&editor, id).await.unwrap();
    let removed = entry::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed.deleted_by_id, Some(created.created_by_id));
    assert!(store.find(&editor, id).await.ok().flatten().is_none());
    let page = store.list(&editor, &TableQuery::new()).await.unwrap();
    assert_eq!(page.total(), Some(0));
}
