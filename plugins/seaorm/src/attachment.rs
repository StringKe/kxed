//! 附件列：JSON 列里存对象 key、类型、字节数与客户端文件名，对象本身在对象存储里。

use kxed_core::{AppErr, FilePart};
use kxed_plugin_object_store::object_store::Error as StoreError;
use kxed_plugin_object_store::{FilePartStore, ObjectPath, ObjectStoreClient, ObjectStoreError};
use sea_orm::FromJsonQueryResult;
use serde::{Deserialize, Serialize};

/// 业务表的附件列，实体字段写 `Attachment`，可空列写 `Option<Attachment>`，列类型 `Json`。
/// 行删除时对象不会自动删除，应用在 Task 里对删掉的行调用 [`Attachment::delete`]。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, FromJsonQueryResult)]
pub struct Attachment {
    pub key: String,
    pub mime: String,
    pub bytes: u64,
    pub filename: String,
}

impl Attachment {
    /// 把上传的文件写到 `path`（服务端生成的 key，同名对象被覆盖）并返回列值；`mime` 是按内容判定的类型，
    /// `filename` 是客户端自报的文件名，只用于显示。出错时对象不会出现，错误同 [`FilePartStore::store`]。
    pub async fn store(
        stores: &ObjectStoreClient,
        path: &ObjectPath,
        file: FilePart<'_>,
    ) -> Result<Self, AppErr> {
        let filename = file.file_name().to_owned();
        let stored = file.store(stores, path).await?;
        Ok(Self {
            key: stored.path.to_string(),
            mime: stored.mime.to_owned(),
            bytes: stored.size,
            filename,
        })
    }

    /// 删除对象；对象已不存在时同样成功，可重复调用。disk 配了 `mirror_to` 时，主存储已没有对象也会删镜像里的副本，
    /// 镜像删除失败（`mirror_policy = "fail"`）返回 [`ObjectStoreError::Mirror`]，Task 重试时补删。
    pub async fn delete(&self, stores: &ObjectStoreClient) -> Result<(), ObjectStoreError> {
        let path = ObjectPath::parse(&self.key)
            .map_err(|source| ObjectStoreError::Store(StoreError::InvalidPath { source }))?;
        match stores.delete(&path).await {
            Err(error) if error.is_not_found() => Ok(()),
            result => result,
        }
    }
}
