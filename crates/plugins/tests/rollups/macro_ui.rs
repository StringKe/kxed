use kxed_plugins::rollups::{RollupKey, RollupMeasures, RollupSlice, UtcDay};
use kxed_plugins::seaorm::sea_orm::prelude::DateTimeUtc;

mod bucket_entity {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "event_stat_buckets")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub project_id: i64,
        pub bucket_at: DateTimeUtc,
        pub event: String,
        pub events: i64,
        pub revenue: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, RollupKey)]
#[rollup(entity = bucket_entity::Entity)]
struct EventBucketKey {
    #[rollup(column = "ProjectId")]
    project_id: i64,
    #[rollup(column = "BucketAt")]
    bucket_at: DateTimeUtc,
    #[rollup(column = "Event")]
    event: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, RollupSlice)]
#[rollup(entity = bucket_entity::Entity)]
struct EventBucketSlice {
    #[rollup(column = "ProjectId")]
    project_id: i64,
    #[rollup(column = "BucketAt", day)]
    bucket_at: Option<DateTimeUtc>,
}

#[derive(Clone, Debug, PartialEq, Eq, RollupMeasures)]
#[rollup(entity = bucket_entity::Entity)]
struct EventBucketMeasures {
    #[rollup(column = "Events", default = 0)]
    events: i64,
    #[rollup(column = "Revenue", default = 0)]
    revenue: i64,
}

#[test]
fn derived_rollup_macros_bind_entity_columns_conditions_and_zero_measures() {
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();
    let ts = day.start_datetime();
    let key = EventBucketKey {
        project_id: 7,
        bucket_at: ts,
        event: "signup".to_owned(),
    };
    assert_eq!(EventBucketKey::table_name(), "event_stat_buckets");
    assert_eq!(EventBucketKey::COLUMNS.len(), 3);
    assert_eq!(key.to_column_values().len(), 3);
    assert!(key.estimated_bytes() > 0);

    let fine = EventBucketSlice {
        project_id: 7,
        bucket_at: Some(ts),
    };
    let coarse = EventBucketSlice {
        project_id: 7,
        bucket_at: None,
    };
    assert_eq!(fine.day(), Some(day));
    assert_eq!(coarse.day(), None);
    assert!(EventBucketSlice::DAY_COLUMN.is_some());
    let many: Vec<EventBucketSlice> = (0..450)
        .map(|project_id| EventBucketSlice {
            project_id,
            bucket_at: None,
        })
        .collect();
    assert_eq!(EventBucketSlice::batch_conditions(&many).len(), 3);

    let zero = EventBucketMeasures::zero();
    assert_eq!(
        zero,
        EventBucketMeasures {
            events: 0,
            revenue: 0
        }
    );
    assert_eq!(zero.to_column_values().len(), 2);
}

#[test]
fn invalid_rollup_derive_inputs_fail_at_compile_time() {
    trybuild::TestCases::new().compile_fail("tests/rollups/ui/fail/*.rs");
}
