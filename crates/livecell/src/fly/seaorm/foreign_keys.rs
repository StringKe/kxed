use crate::fly::ResourceError;
use sea_orm::{ColumnTrait, EntityTrait, Iterable, PrimaryKeyToColumn};
use std::collections::BTreeSet;

pub(super) type KeyPairs<O, R> = Vec<(<O as EntityTrait>::Column, <R as EntityTrait>::Column)>;

pub(super) fn validate<O: EntityTrait, R: EntityTrait>(
    keys: impl IntoIterator<Item = (O::Column, R::Column)>,
) -> Result<KeyPairs<O, R>, ResourceError> {
    let keys: Vec<_> = keys.into_iter().collect();
    let owner_keys: BTreeSet<_> = O::PrimaryKey::iter()
        .map(|key| key.into_column().json_key().to_string())
        .collect();
    let mapped: BTreeSet<_> = keys
        .iter()
        .map(|(owner, _)| owner.json_key().to_string())
        .collect();
    let foreign: BTreeSet<_> = keys
        .iter()
        .map(|(_, related)| related.json_key().to_string())
        .collect();
    if keys.is_empty()
        || owner_keys != mapped
        || mapped.len() != keys.len()
        || foreign.len() != keys.len()
    {
        return Err(ResourceError::failed(
            "A relation must map every owner primary key to a distinct foreign column",
        ));
    }
    if keys
        .iter()
        .any(|(owner, related)| owner.def().get_column_type() != related.def().get_column_type())
    {
        return Err(ResourceError::failed(
            "Relation foreign columns must use the owner key column types",
        ));
    }
    Ok(keys)
}
