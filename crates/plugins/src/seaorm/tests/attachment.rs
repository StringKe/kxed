//! `Attachment` 经 `Attachment::store` 写入对象存储后落库往返，`delete` 之后对象不可见且可重复删除。
#![cfg(all(feature = "seaorm-sqlite", feature = "seaorm-object-store"))]

use crate::object_store::{AppCtxObjectStore, ObjectPath, ObjectStoreClient, ObjectStorePlugin};
use crate::seaorm::Attachment;
use kxed_core::http::body::Body;
use kxed_core::http::extract::FromRequest;
use kxed_core::http::{Request, header};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, EntityTrait};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";

mod document {
    use crate::seaorm::Attachment;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_attachment_documents")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        #[sea_orm(column_type = "Json")]
        pub file: Attachment,
        #[sea_orm(column_type = "Json", nullable)]
        pub backup: Option<Attachment>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

async fn upload(stores: &ObjectStoreClient, path: &ObjectPath) -> Result<Attachment, AppErr> {
    let mut body = b"--X\r\nContent-Disposition: form-data; name=\"doc\"; filename=\"scan.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    body.extend_from_slice(PNG);
    body.extend_from_slice(b"\r\n--X--\r\n");
    let request = Request::builder()
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .body(Body::from(body))
        .unwrap();
    let mut form = Multipart::from_request(request, &()).await.unwrap();
    let rule = FileRule::new().max_bytes(4096);
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            return Attachment::store(stores, path, *file).await;
        }
    }
    Err(AppErr::bad_request("file is required"))
}

#[tokio::test]
async fn an_attachment_round_trips_through_a_json_column_and_disappears_after_delete() {
    let db = &Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE kxed_attachment_documents (id INTEGER PRIMARY KEY, file TEXT NOT NULL, backup TEXT)",
    )
    .await
    .unwrap();

    let stores = ObjectStoreClient::memory();
    let path = ObjectPath::from("documents/1");
    let attachment = upload(&stores, &path).await.unwrap();
    assert_eq!(
        attachment,
        Attachment {
            key: "documents/1".to_owned(),
            mime: "image/png".to_owned(),
            bytes: PNG.len() as u64,
            filename: "scan.png".to_owned(),
        }
    );
    assert_eq!(stores.get(&path).await.unwrap().as_ref(), PNG);

    document::ActiveModel {
        id: Set(1),
        file: Set(attachment.clone()),
        backup: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    let row = document::Entity::find_by_id(1)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((row.file.clone(), row.backup), (attachment, None));

    row.file.delete(&stores).await.unwrap();
    assert!(!stores.exists(&path).await.unwrap());
    assert!(stores.get(&path).await.unwrap_err().is_not_found());
    row.file.delete(&stores).await.unwrap();
}

/// Task 重试删除时主存储（本机目录）已没有对象、镜像里还留着副本：`delete` 照样删掉镜像副本再按已删除返回。
#[tokio::test]
async fn a_retried_delete_removes_the_copy_left_in_the_mirror() {
    let (primary, backup) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut running = PluginHarness::new()
        .config_override("object_store.default", "primary")
        .config_override(
            "object_store.disks.primary.local.root",
            primary.path().display().to_string(),
        )
        .config_override(
            "object_store.disks.backup.local.root",
            backup.path().display().to_string(),
        )
        .config_override("object_store.disks.primary.mirror_to", "backup")
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let mirror = ctx.object_store_of("backup").unwrap();
    let attachment = Attachment {
        key: "documents/2".to_owned(),
        mime: "image/png".to_owned(),
        bytes: PNG.len() as u64,
        filename: "scan.png".to_owned(),
    };
    let path = ObjectPath::from("documents/2");
    mirror.put(&path, PNG).await.unwrap();
    attachment
        .delete(&ctx.object_store().unwrap())
        .await
        .unwrap();
    assert!(!mirror.exists(&path).await.unwrap());
    running.shutdown().await.unwrap();
}
