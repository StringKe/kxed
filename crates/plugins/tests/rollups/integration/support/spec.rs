use async_trait::async_trait;
use kxed_plugins::rollups::{
    RollupError, RollupKey, RollupMeasures, RollupSlice, RollupSource, RollupSourceSpec,
    RollupSpec, SnapshotCtx, UtcDay,
};
use kxed_plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

pub mod raw_event {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "raw_events")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub project_id: i64,
        pub group_name: String,
        pub day: String,
        pub occurred_at: DateTimeUtc,
        pub updated_at: DateTimeUtc,
        pub amount: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod event_rollup {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "event_rollups")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub project_id: i64,
        #[sea_orm(primary_key, auto_increment = false)]
        pub day: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub group_name: String,
        pub events: i64,
        pub amount_sum: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, RollupKey)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventRollupKey {
    #[rollup(column = "ProjectId")]
    pub project_id: i64,
    #[rollup(column = "Day")]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, RollupSlice)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventRollupSlice {
    #[rollup(column = "ProjectId")]
    pub project_id: i64,
    #[rollup(column = "Day", day)]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, RollupMeasures)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventRollupMeasures {
    #[rollup(column = "Events", default = 0)]
    pub events: i64,
    #[rollup(column = "AmountSum", default = 0)]
    pub amount_sum: i64,
}

/// 测试用强类型汇总表规范，支持按版本号切换、延迟成熟、注入失败与细片观测。
#[derive(Clone)]
pub struct EventRollupSpec<const V: i32 = 1> {
    pub rebuildable_from: UtcDay,
    pub delayed_by: Duration,
    pub fail_recompute: Arc<AtomicBool>,
    pub recompute_calls: Arc<AtomicUsize>,
    pub use_fine_day_slices: bool,
    pub marked_only: bool,
}

impl<const V: i32> EventRollupSpec<V> {
    pub fn new(rebuildable_from: UtcDay) -> Self {
        Self {
            rebuildable_from,
            delayed_by: Duration::ZERO,
            fail_recompute: Arc::new(AtomicBool::new(false)),
            recompute_calls: Arc::new(AtomicUsize::new(0)),
            use_fine_day_slices: false,
            marked_only: false,
        }
    }
}

#[async_trait]
impl<const V: i32> RollupSpec for EventRollupSpec<V> {
    type Key = EventRollupKey;
    type Slice = EventRollupSlice;
    type Measures = EventRollupMeasures;

    const NAME: &'static str = "event_rollups";
    const VERSION: i32 = V;

    fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>> {
        if self.marked_only {
            return vec![Box::new(RollupSourceSpec::<
                raw_event::Entity,
                EventRollupSlice,
            >::marked_only())];
        }
        let mut primary = RollupSourceSpec::<raw_event::Entity, EventRollupSlice>::one(
            raw_event::Column::UpdatedAt,
            |row| {
                Some(EventRollupSlice {
                    project_id: row.project_id,
                    day: row.day.clone(),
                    group_name: Some(row.group_name.clone()),
                })
            },
        )
        .with_lookback(Duration::from_secs(120))
        .with_watched_columns(&[raw_event::Column::GroupName, raw_event::Column::Day]);
        if !self.delayed_by.is_zero() {
            primary = primary.with_delayed_by(self.delayed_by);
        }
        vec![Box::new(primary)]
    }

    async fn recompute(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slices: &[Self::Slice],
    ) -> Result<BTreeMap<Self::Key, Self::Measures>, RollupError> {
        self.recompute_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_recompute.load(Ordering::SeqCst) {
            return Err(RollupError::Storage("injected recompute crash".to_owned()));
        }
        let cutoff = snapshot.moment();
        let mature_cutoff = kxed_plugins::rollups::sub_duration(cutoff, self.delayed_by);
        let mut results: BTreeMap<EventRollupKey, EventRollupMeasures> = BTreeMap::new();
        for slice in slices {
            let mut query = raw_event::Entity::find()
                .filter(raw_event::Column::ProjectId.eq(slice.project_id))
                .filter(raw_event::Column::Day.eq(slice.day.clone()))
                .filter(raw_event::Column::UpdatedAt.lt(mature_cutoff));
            if let Some(group) = &slice.group_name {
                query = query.filter(raw_event::Column::GroupName.eq(group.clone()));
            }
            let rows = query
                .all(snapshot.txn())
                .await
                .map_err(|error| RollupError::Storage(error.to_string()))?;
            for row in rows {
                let key = EventRollupKey {
                    project_id: row.project_id,
                    day: row.day,
                    group_name: row.group_name,
                };
                let entry = results.entry(key).or_insert_with(EventRollupMeasures::zero);
                entry.events += 1;
                entry.amount_sum += row.amount;
            }
        }
        Ok(results)
    }

    async fn day_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
    ) -> Result<Vec<Self::Slice>, RollupError> {
        let day_str = day.to_string();
        if self.use_fine_day_slices {
            let rows = raw_event::Entity::find()
                .filter(raw_event::Column::Day.eq(day_str.clone()))
                .all(snapshot.txn())
                .await
                .map_err(|error| RollupError::Storage(error.to_string()))?;
            let mut groups: BTreeSet<(i64, String)> = BTreeSet::new();
            for row in rows {
                groups.insert((row.project_id, row.group_name));
            }
            return Ok(groups
                .into_iter()
                .map(|(project_id, group_name)| EventRollupSlice {
                    project_id,
                    day: day_str.clone(),
                    group_name: Some(group_name),
                })
                .collect());
        }
        Ok(vec![EventRollupSlice {
            project_id: 1,
            day: day_str,
            group_name: None,
        }])
    }

    fn rebuildable_from(&self) -> UtcDay {
        self.rebuildable_from
    }
}
