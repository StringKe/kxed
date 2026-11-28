use super::column::to_upper_camel_case;
use super::expand_with_root;
use quote::quote;

#[test]
fn upper_camel_case_matches_seaorm_column_variants() {
    for (input, expected) in [
        ("tenant_id", "TenantId"),
        ("lock_version", "LockVersion"),
        ("created_by_id", "CreatedById"),
        ("user_id_2", "UserId2"),
        ("a__b", "AB"),
        ("alreadyCamel", "AlreadyCamel"),
        ("HTTPServer", "HttpServer"),
        ("type", "Type"),
    ] {
        assert_eq!(to_upper_camel_case(input), expected, "{input}");
    }
}

#[test]
fn stacked_macros_expand_with_facade_and_plugins_paths() {
    let item = quote! {
        #[audit(history)]
        #[lock_version]
        #[derive(Clone, Debug, DeriveEntityModel)]
        #[sea_orm(table_name = "orders")]
        pub struct Model {
            #[sea_orm(primary_key)]
            pub id: i64,
            pub tenant_id: String,
            #[audit(redact)]
            pub secret: String,
            pub lock_version: i64,
        }
    };
    let facade_root = quote!(::kxed::plugins::seaorm);
    let expanded = expand_with_root("tenant", quote!(), item.clone(), &facade_root)
        .unwrap()
        .to_string();
    assert!(expanded.contains(":: kxed :: plugins :: seaorm :: audit :: Audited"));
    assert!(expanded.contains(":: kxed :: plugins :: seaorm :: tenant :: TenantScoped"));
    assert!(expanded.contains(":: kxed :: plugins :: seaorm :: lock_version :: LockVersion"));
    assert!(expanded.contains("update_checked_in"));
    assert!(expanded.contains("TenantRecorded"));
    assert!(expanded.contains("without_trashed"));

    let plugins_root = quote!(::kxed_plugins::seaorm);
    let direct = expand_with_root("tenant", quote!(), item, &plugins_root)
        .unwrap()
        .to_string();
    assert!(direct.contains(":: kxed_plugins :: seaorm :: audit :: Audited"));
    assert!(direct.contains(":: kxed_plugins :: seaorm :: tenant :: TenantScoped"));
    assert!(direct.contains(":: kxed_plugins :: seaorm :: lock_version :: LockVersion"));
}

#[test]
fn rejects_invalid_entity_macro_usage() {
    let root = quote!(::kxed::plugins::seaorm);
    let cases = [
        (
            "audit",
            quote!(history, behavior = false),
            quote! {
                #[derive(DeriveEntityModel)]
                #[sea_orm(table_name = "orders")]
                pub struct Model { pub id: i64 }
            },
            "remove `behavior = false`",
        ),
        (
            "tenant",
            quote!(),
            quote! {
                #[derive(DeriveEntityModel)]
                pub struct Model { pub id: i64, pub tenant_id: bool }
            },
            "must be i64, Uuid or String",
        ),
        (
            "lock_version",
            quote!(),
            quote! {
                #[derive(DeriveEntityModel)]
                pub struct Model { pub id: i64, pub lock_version: i32 }
            },
            "must be i64",
        ),
        (
            "audit",
            quote!(param = "order"),
            quote! {
                #[tenant(param = "order")]
                #[derive(DeriveEntityModel)]
                #[sea_orm(table_name = "orders")]
                pub struct Model { pub id: i64, pub tenant_id: i64 }
            },
            "duplicate `param`",
        ),
    ];
    for (own, attr, item, expected) in cases {
        let err = expand_with_root(own, attr, item, &root)
            .expect_err("expected compile error")
            .to_string();
        assert!(err.contains(expected), "{err}");
    }
}
