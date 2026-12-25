use super::{form, record, resource};
use crate::support::FlyPaths;
use quote::quote;
use syn::{DeriveInput, parse_quote};

fn test_paths() -> FlyPaths {
    FlyPaths {
        livecell: quote!(::kxed_livecell),
        serde_json: quote!(::serde_json),
    }
}

#[test]
fn fly_record_expands_explicit_id_fields_mod_and_conversions() {
    let input: DeriveInput = parse_quote! {
        pub struct OrderRow {
            #[fly(id)]
            order_id: u64,
            #[fly(rename = "customer_name")]
            customer: String,
            #[fly(skip)]
            internal_note: String,
        }
    };
    let rendered = record::expand(&input, &test_paths()).unwrap().to_string();
    assert!(rendered.contains("pub mod order_row_fields"));
    assert!(rendered.contains("pub const KEY : & str = \"order_id\""));
    assert!(rendered.contains("pub const ORDER_ID : & str = \"order_id\""));
    assert!(rendered.contains("pub const CUSTOMER_NAME : & str = \"customer_name\""));
    assert!(!rendered.contains("INTERNAL_NOTE"));
    assert!(rendered.contains("pub const KEY_FIELD : & 'static str = \"order_id\""));
    assert!(rendered.contains("pub fn fly_id (& self)"));
    assert!(rendered.contains("pub fn to_fly_map"));
    assert!(rendered.contains("pub fn from_fly_map"));
    assert!(rendered.contains("pub fn to_fly_record"));
    assert!(rendered.contains("pub fn from_fly_record"));
    assert!(rendered.contains("pub fn into_row"));
    assert!(rendered.contains("pub fn project_cells"));
}

#[test]
fn fly_record_defaults_to_id_field_and_custom_fields_mod() {
    let input: DeriveInput = parse_quote! {
        #[fly(fields_mod = "user_cols")]
        struct User {
            id: String,
            email: String,
        }
    };
    let rendered = record::expand(&input, &test_paths()).unwrap().to_string();
    assert!(rendered.contains("mod user_cols"));
    assert!(rendered.contains("pub const KEY_FIELD : & 'static str = \"id\""));
    assert!(rendered.contains("pub const EMAIL : & str = \"email\""));
}

#[test]
fn fly_record_rejects_missing_or_duplicate_id_and_invalid_shapes() {
    let cases: [(DeriveInput, &str); 5] = [
        (
            parse_quote! { struct NoId { title: String } },
            "requires a field marked #[fly(id)] or named `id`",
        ),
        (
            parse_quote! {
                struct DupId {
                    #[fly(id)]
                    a: u64,
                    #[fly(id)]
                    b: u64,
                }
            },
            "at most one #[fly(id)]",
        ),
        (
            parse_quote! {
                struct SkippedId {
                    #[fly(id, skip)]
                    id: u64,
                }
            },
            "both #[fly(id)] and #[fly(skip)]",
        ),
        (
            parse_quote! { struct TupleRow(u64, String); },
            "requires named fields",
        ),
        (
            parse_quote! { enum NotStruct { A } },
            "only supports structs",
        ),
    ];
    for (input, expected) in cases {
        let err = record::expand(&input, &test_paths())
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn fly_form_expands_trim_default_rename_and_field_errors() {
    let input: DeriveInput = parse_quote! {
        pub struct CreateOrderForm {
            #[fly(trim)]
            title: String,
            #[fly(rename = "unit_price")]
            price: i64,
            #[fly(default)]
            tags: Vec<String>,
            #[fly(skip)]
            computed: bool,
        }
    };
    let rendered = form::expand(&input, &test_paths()).unwrap().to_string();
    assert!(rendered.contains("pub const FIELD_NAMES : & 'static [& 'static str] = & [\"title\" , \"unit_price\" , \"tags\"]"));
    assert!(rendered.contains("pub fn from_fly_map"));
    assert!(rendered.contains("pub fn from_fly_payload_errors"));
    assert!(rendered.contains("pub fn from_fly_payload"));
    assert!(rendered.contains("text . trim ()"));
    assert!(rendered.contains("ResourceError :: from_validation"));
    assert!(rendered.contains("FieldErrors :: new ()"));
}

#[test]
fn fly_form_rejects_invalid_attributes_and_shapes() {
    let cases: [(DeriveInput, &str); 3] = [
        (
            parse_quote! {
                struct BadAttr {
                    #[fly(unknown)]
                    title: String,
                }
            },
            "unsupported #[fly(...)] argument",
        ),
        (
            parse_quote! {
                struct EmptyRename {
                    #[fly(rename = "  ")]
                    title: String,
                }
            },
            "must not be empty",
        ),
        (
            parse_quote! { struct TupleForm(String); },
            "requires named fields",
        ),
    ];
    for (input, expected) in cases {
        let err = form::expand(&input, &test_paths()).unwrap_err().to_string();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn fly_resource_expands_seaorm_bridge_with_permissions_and_soft_delete() {
    let input: DeriveInput = parse_quote! {
        #[fly(
            entity = post::Entity,
            label = "Post",
            plural = "Posts",
            permission = "cms:posts",
            soft_delete,
            version_field = "lock_version",
            custom_table,
            custom_actions
        )]
        pub struct PostsResource {
            store: SeaOrmStore<post::Entity>,
        }
    };
    let rendered = resource::expand(&input, &test_paths()).unwrap().to_string();
    assert!(rendered.contains("ResourceContract for PostsResource"));
    assert!(
        rendered.contains("fn label () -> :: std :: string :: String { \"Post\" . to_owned () }")
    );
    assert!(
        rendered.contains(
            "fn plural_label () -> :: std :: string :: String { \"Posts\" . to_owned () }"
        )
    );
    assert!(rendered.contains("viewer . can (\"cms:posts:list\")"));
    assert!(rendered.contains("viewer . can (\"cms:posts:restore\")"));
    assert!(rendered.contains("list_deleted"));
    assert!(rendered.contains("restore"));
    assert!(rendered.contains("version_field () -> :: core :: option :: Option < & 'static str > { :: core :: option :: Option :: Some (\"lock_version\") }"));
    assert!(rendered.contains("Self :: resource_table (state)"));
    assert!(rendered.contains("Self :: resource_actions ()"));
}

#[test]
fn fly_resource_rejects_missing_entity_and_conflicting_access() {
    let cases: [(DeriveInput, &str); 2] = [
        (
            parse_quote! { struct MissingEntity { store: i32 } },
            "requires #[fly(entity = path::Entity)]",
        ),
        (
            parse_quote! {
                #[fly(entity = post::Entity, permission = "cms:posts", custom_access)]
                struct ConflictAccess { store: i32 }
            },
            "cannot combine `permission = ...` with `custom_access`",
        ),
    ];
    for (input, expected) in cases {
        let err = resource::expand(&input, &test_paths())
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{err}");
    }
}
