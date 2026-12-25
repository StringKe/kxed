use super::{key, measures, parse, slice};
use quote::quote;
use syn::{DeriveInput, parse_quote};

fn parse_error(input: DeriveInput, kind: parse::DeriveKind) -> String {
    match parse::parse(&input, kind) {
        Ok(_) => panic!("derive must reject invalid rollup input"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn rollup_key_expands_entity_columns_and_query_decode() {
    let input: DeriveInput = parse_quote! {
        #[rollup(entity = event_stat_buckets::Entity)]
        struct EventBucketKey {
            #[rollup(column = "ProjectId")]
            project_id: i64,
            #[rollup(column = "Event")]
            event: String,
        }
    };
    let tokens = key::expand(&input, &quote!(::kxed::plugins::rollups))
        .unwrap()
        .to_string();
    assert!(tokens.contains("impl :: kxed :: plugins :: rollups :: RollupKey for EventBucketKey"));
    assert!(tokens.contains("type Entity = event_stat_buckets :: Entity"));
    assert!(tokens.contains("Column :: ProjectId"));
    assert!(tokens.contains("Column :: Event"));
    assert!(tokens.contains("from_query_result"));
}

#[test]
fn rollup_slice_handles_optional_prefix_and_day_column() {
    let input: DeriveInput = parse_quote! {
        #[rollup(entity = event_stat_buckets::Entity)]
        struct EventBucketSlice {
            #[rollup(column = "ProjectId")]
            project_id: i64,
            #[rollup(column = "BucketAt", day)]
            bucket_at: Option<DateTimeUtc>,
        }
    };
    let tokens = slice::expand(&input, &quote!(::kxed_plugins::rollups))
        .unwrap()
        .to_string();
    assert!(tokens.contains("impl :: kxed_plugins :: rollups :: RollupSlice for EventBucketSlice"));
    assert!(
        tokens
            .contains("if let :: core :: option :: Option :: Some (ref value) = self . bucket_at")
    );
    assert!(tokens.contains("DAY_COLUMN"));
    assert!(tokens.contains("Column :: BucketAt"));
    assert!(tokens.contains("RollupDayValue :: to_utc_day (& self . bucket_at)"));
}

#[test]
fn rollup_measures_expands_defaults_and_column_values() {
    let input: DeriveInput = parse_quote! {
        #[rollup(entity = event_stat_buckets::Entity)]
        struct EventBucketMeasures {
            #[rollup(column = "Events", default = 0)]
            events: i64,
            #[rollup(column = "Amount")]
            amount: i64,
        }
    };
    let tokens = measures::expand(&input, &quote!(::kxed::plugins::rollups))
        .unwrap()
        .to_string();
    assert!(
        tokens.contains(
            "impl :: kxed :: plugins :: rollups :: RollupMeasures for EventBucketMeasures"
        )
    );
    assert!(tokens.contains("events : 0"));
    assert!(tokens.contains("amount : :: core :: default :: Default :: default ()"));
    assert!(tokens.contains("Column :: Events"));
    assert!(tokens.contains("Column :: Amount"));
}

#[test]
fn invalid_rollup_attributes_produce_clear_compile_errors() {
    let cases: [(DeriveInput, parse::DeriveKind, &str); 11] = [
        (
            parse_quote! {
                struct MissingEntity {
                    #[rollup(column = "Id")]
                    id: i64,
                }
            },
            parse::DeriveKind::Key,
            "requires #[rollup(entity = path::Entity)]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct MissingColumn {
                    id: i64,
                }
            },
            parse::DeriveKind::Key,
            "requires #[rollup(column = \"Variant\")]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity, unknown = "x")]
                struct UnknownStructAttr {
                    #[rollup(column = "Id")]
                    id: i64,
                }
            },
            parse::DeriveKind::Slice,
            "unsupported #[rollup] argument on struct",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct UnknownFieldAttr {
                    #[rollup(column = "Id", bogus = 1)]
                    id: i64,
                }
            },
            parse::DeriveKind::Measures,
            "unsupported #[rollup] argument on field",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct DayOnKey {
                    #[rollup(column = "Day", day)]
                    day: String,
                }
            },
            parse::DeriveKind::Key,
            "only supported on #[derive(RollupSlice)]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct DefaultOnSlice {
                    #[rollup(column = "Id", default = 0)]
                    id: i64,
                }
            },
            parse::DeriveKind::Slice,
            "only supported on #[derive(RollupMeasures)]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct DuplicateDay {
                    #[rollup(column = "DayA", day)]
                    a: String,
                    #[rollup(column = "DayB", day)]
                    b: String,
                }
            },
            parse::DeriveKind::Slice,
            "at most one #[rollup(day)]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct DuplicateColumn {
                    #[rollup(column = "Id")]
                    a: i64,
                    #[rollup(column = "Id")]
                    b: i64,
                }
            },
            parse::DeriveKind::Key,
            "duplicate #[rollup(column = \"Id\")]",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct InvalidVariant {
                    #[rollup(column = "not valid")]
                    a: i64,
                }
            },
            parse::DeriveKind::Key,
            "not a valid SeaORM Entity::Column variant",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct GenericKey<T> {
                    #[rollup(column = "Id")]
                    id: T,
                }
            },
            parse::DeriveKind::Key,
            "does not support generic parameters",
        ),
        (
            parse_quote! {
                #[rollup(entity = demo::Entity)]
                struct TupleSlice(i64);
            },
            parse::DeriveKind::Slice,
            "struct with named fields",
        ),
    ];
    for (input, kind, expected) in cases {
        let message = parse_error(input, kind);
        assert!(
            message.contains(expected),
            "expected `{expected}` in `{message}`"
        );
    }
}
