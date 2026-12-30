use super::{DataScope, SeaOrmStore, StoreResult};
use crate::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceError};
use crate::sdui::Viewer;
use sea_orm::entity::prelude::{DateTimeUtc, Uuid};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, EntityTrait, IdenStatic, Iterable, Value as SeaValue,
};
use std::sync::Arc;

const AUDIT_COLUMNS: [&str; 9] = [
    "created_at",
    "created_by_id",
    "created_by_type",
    "updated_at",
    "updated_by_id",
    "updated_by_type",
    "deleted_at",
    "deleted_by_id",
    "deleted_by_type",
];

#[derive(Clone)]
pub(super) enum Audit<E: EntityTrait> {
    Absent,
    Unconfigured,
    Active(StoreAudit<E>),
}

impl<E: EntityTrait> Audit<E> {
    pub(super) fn detect() -> Self {
        if E::Column::iter().any(|column| column.as_str() == AUDIT_COLUMNS[6]) {
            Self::Unconfigured
        } else {
            Self::Absent
        }
    }
}

#[derive(Clone)]
pub(super) struct StoreAudit<E: EntityTrait> {
    source: Arc<dyn RecordAudit>,
    created: Group<E::Column>,
    updated: Group<E::Column>,
    deleted: Group<E::Column>,
}

#[derive(Clone, Copy)]
struct Group<T> {
    at: T,
    id: T,
    kind: T,
}

impl<T> Group<T> {
    fn items(self) -> [T; 3] {
        [self.at, self.id, self.kind]
    }
}

impl Group<SeaValue> {
    fn nulls(&self) -> Self {
        Self {
            at: self.at.as_null(),
            id: self.id.as_null(),
            kind: self.kind.as_null(),
        }
    }
}

impl<E: EntityTrait> StoreAudit<E> {
    fn new(source: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {
        let column = |index: usize| {
            let name = AUDIT_COLUMNS[index];
            E::Column::iter()
                .find(|column| column.as_str() == name)
                .ok_or_else(|| {
                    ResourceError::failed(format!("Audited entity has no {name} column"))
                })
        };
        let group = |first: usize| -> Result<Group<E::Column>, ResourceError> {
            Ok(Group {
                at: column(first)?,
                id: column(first + 1)?,
                kind: column(first + 2)?,
            })
        };
        let audit = Self {
            source,
            created: group(0)?,
            updated: group(3)?,
            deleted: group(6)?,
        };
        audit.check_types()?;
        Ok(audit)
    }

    fn check_types(&self) -> Result<(), ResourceError> {
        if self
            .deleted
            .items()
            .iter()
            .any(|column| !column.def().is_null())
        {
            return Err(ResourceError::failed(
                "Audited entity must declare nullable deleted_* columns",
            ));
        }
        let ids = [
            SeaValue::BigInt(Some(0)),
            SeaValue::Uuid(Some(Uuid::nil())),
            SeaValue::String(Some(String::new())),
        ];
        let fits = ids.into_iter().any(|id| {
            let actor = Group {
                at: SeaValue::from(now()),
                id,
                kind: SeaValue::String(Some(String::new())),
            };
            let mut model = <E::ActiveModel as ActiveModelTrait>::default();
            put::<E>(&mut model, self.created, actor.clone()).is_ok()
                && put::<E>(&mut model, self.updated, actor.clone()).is_ok()
                && put::<E>(&mut model, self.deleted, actor.nulls()).is_ok()
        });
        if fits {
            Ok(())
        } else {
            Err(ResourceError::failed(
                "Audited entity must use DateTimeUtc times, String actor types and one actor id type",
            ))
        }
    }

    fn actor(&self, viewer: &Viewer) -> Result<Group<SeaValue>, ResourceError> {
        let AuditStamp {
            actor_type,
            actor_id,
        } = self.source.stamp(viewer)?;
        let id = match actor_id {
            AuditActorId::Int(id) => SeaValue::BigInt(Some(id)),
            AuditActorId::Uuid(bytes) => SeaValue::Uuid(Some(Uuid::from_bytes(bytes))),
            AuditActorId::Text(id) => SeaValue::String(Some(id.to_string())),
        };
        Ok(Group {
            at: SeaValue::from(now()),
            id,
            kind: SeaValue::String(Some(actor_type.to_string())),
        })
    }

    fn visible(&self) -> Condition {
        Condition::all().add(self.deleted.at.is_null())
    }

    fn removed(&self) -> Condition {
        Condition::all().add(self.deleted.at.is_not_null())
    }
}

impl<E: EntityTrait> SeaOrmStore<E> {
    /// 启用审计后新建与修改记录操作者，删除改为软删除，读取只返回未删除的行。
    pub fn with_audit(mut self, audit: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {
        let audit = StoreAudit::new(audit)?;
        if self.columns.values().any(|rule| {
            (rule.create || rule.update) && AUDIT_COLUMNS.contains(&rule.column.as_str())
        }) {
            return Err(ResourceError::failed(
                "Audit columns cannot be written by clients",
            ));
        }
        self.audit = Audit::Active(audit);
        Ok(self)
    }

    fn active(&self) -> Result<Option<&StoreAudit<E>>, ResourceError> {
        match &self.audit {
            Audit::Absent => Ok(None),
            Audit::Unconfigured => Err(ResourceError::failed(
                "Audited entity requires SeaOrmStore::with_audit",
            )),
            Audit::Active(audit) => Ok(Some(audit)),
        }
    }

    /// 写入与单条读取都经这里取 scope，只作用于未删除的行；只有列表与回收站另传可见条件。
    pub(super) async fn resolve(&self, viewer: &Viewer) -> StoreResult<DataScope<E>> {
        self.resolve_visible(viewer, self.visibility()?).await
    }

    pub(super) async fn resolve_visible(
        &self,
        viewer: &Viewer,
        visible: Option<Condition>,
    ) -> StoreResult<DataScope<E>> {
        let scope = (self.scope)(viewer.clone()).await?;
        Ok(match visible {
            Some(visible) => scope.restrict(visible),
            None => scope,
        })
    }

    pub(super) fn visibility(&self) -> StoreResult<Option<Condition>> {
        Ok(self.active()?.map(StoreAudit::visible))
    }

    pub(super) fn deleted(&self) -> StoreResult<Option<Condition>> {
        Ok(self.active()?.map(StoreAudit::removed))
    }

    pub(super) fn deleted_at(&self) -> StoreResult<Option<E::Column>> {
        Ok(self.active()?.map(|audit| audit.deleted.at))
    }

    pub(super) fn stamp_created(
        &self,
        viewer: &Viewer,
        model: &mut E::ActiveModel,
    ) -> StoreResult<()> {
        let Some(audit) = self.active()? else {
            return Ok(());
        };
        let actor = audit.actor(viewer)?;
        put::<E>(model, audit.deleted, actor.nulls())?;
        put::<E>(model, audit.created, actor.clone())?;
        put::<E>(model, audit.updated, actor)?;
        Ok(())
    }

    pub(super) fn stamp_updated(
        &self,
        viewer: &Viewer,
        model: &mut E::ActiveModel,
    ) -> StoreResult<()> {
        let Some(audit) = self.active()? else {
            return Ok(());
        };
        let actor = audit.actor(viewer)?;
        unset::<E>(model, audit.created);
        unset::<E>(model, audit.deleted);
        put::<E>(model, audit.updated, actor)?;
        Ok(())
    }

    pub(super) fn stamp_restored(
        &self,
        viewer: &Viewer,
        model: &mut E::ActiveModel,
    ) -> StoreResult<()> {
        let Some(audit) = self.active()? else {
            return Ok(());
        };
        let actor = audit.actor(viewer)?;
        unset::<E>(model, audit.created);
        put::<E>(model, audit.deleted, actor.nulls())?;
        put::<E>(model, audit.updated, actor)?;
        Ok(())
    }

    /// `Some` 表示软删除：同一操作者与时刻写入 `updated_*` 与 `deleted_*`。
    pub(super) fn deletion(&self, viewer: &Viewer) -> StoreResult<Option<E::ActiveModel>> {
        let Some(audit) = self.active()? else {
            return Ok(None);
        };
        let actor = audit.actor(viewer)?;
        let mut model = <E::ActiveModel as ActiveModelTrait>::default();
        put::<E>(&mut model, audit.updated, actor.clone())?;
        put::<E>(&mut model, audit.deleted, actor)?;
        Ok(Some(model))
    }
}

fn put<E: EntityTrait>(
    model: &mut E::ActiveModel,
    columns: Group<E::Column>,
    values: Group<SeaValue>,
) -> Result<(), ResourceError> {
    for (column, value) in columns.items().into_iter().zip(values.items()) {
        model
            .try_set(column, value)
            .map_err(|_| ResourceError::failed("Audit columns do not accept the recorded actor"))?;
    }
    Ok(())
}

fn unset<E: EntityTrait>(model: &mut E::ActiveModel, columns: Group<E::Column>) {
    for column in columns.items() {
        model.not_set(column);
    }
}

/// 数据库只保留微秒，截断后写入值与读回值一致。
fn now() -> DateTimeUtc {
    let now = DateTimeUtc::now_utc();
    DateTimeUtc::from_unix_timestamp_nanos((now.unix_timestamp_nanos() / 1_000) * 1_000)
        .unwrap_or(now)
}
