use super::expand::{Kind, expand, humanize, parse, snake};
use quote::quote;
use syn::{DeriveInput, parse_quote};

fn error(input: DeriveInput) -> String {
    match parse(&input) {
        Ok(_) => panic!("the derive must reject this input"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn names_labels_and_kinds_come_from_the_struct() {
    let input: DeriveInput = parse_quote! {
        #[serde(default)]
        struct BillingRules {
            #[settings(label = "Trial length", help = "Days before the first charge")]
            trial_days: u32,
            enabled: bool,
            discount: Option<f64>,
            invoice_prefix: String,
            #[settings(skip)]
            plans: Vec<String>,
        }
    };
    let group = parse(&input).unwrap();
    assert_eq!(
        (group.name.as_str(), group.label.as_str()),
        ("billing_rules", "Billing rules")
    );
    let fields: Vec<(&str, &str, Kind, bool)> = group
        .fields
        .iter()
        .map(|field| {
            (
                field.name.as_str(),
                field.label.as_str(),
                field.kind,
                field.optional,
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            ("trial_days", "Trial length", Kind::Integer, false),
            ("enabled", "Enabled", Kind::Bool, false),
            ("discount", "Discount", Kind::Float, true),
            ("invoice_prefix", "Invoice prefix", Kind::Text, false),
        ]
    );
    assert_eq!(
        group.fields[0].help.as_deref(),
        Some("Days before the first charge")
    );
}

/// 两个 skip 同时写时字段既不进存储也不在设置页出现，派生通过。
#[test]
fn a_serde_skipped_field_is_accepted_when_the_settings_page_skips_it_too() {
    let input: DeriveInput = parse_quote! {
        struct Billing { on: bool, #[serde(skip)] #[settings(skip)] cache: String }
    };
    let group = parse(&input).unwrap();
    assert_eq!(group.fields.len(), 1);
}

#[test]
fn the_struct_attribute_renames_the_group() {
    let input: DeriveInput = parse_quote! {
        #[settings(name = "site.branding", label = "Branding")]
        struct Branding { title: String }
    };
    let group = parse(&input).unwrap();
    assert_eq!(
        (group.name.as_str(), group.label.as_str()),
        ("site.branding", "Branding")
    );
}

#[test]
fn message_keys_are_kept_for_the_settings_page() {
    let input: DeriveInput = parse_quote! {
        #[settings(label_key = "settings-billing")]
        struct Billing {
            #[settings(label_key = "settings-trial-days", help_key = "settings-trial-days-help")]
            trial_days: u32,
            #[settings(label = "Prefix")]
            prefix: String,
        }
    };
    let group = parse(&input).unwrap();
    assert_eq!(group.label_key.as_deref(), Some("settings-billing"));
    assert_eq!(
        group.label, "Billing",
        "the literal label stays the derived default"
    );
    let trial = &group.fields[0];
    assert_eq!(
        (
            trial.label_key.as_deref(),
            trial.help_key.as_deref(),
            trial.label.as_str()
        ),
        (
            Some("settings-trial-days"),
            Some("settings-trial-days-help"),
            "Trial days"
        )
    );
    assert_eq!(
        (
            group.fields[1].label_key.as_deref(),
            group.fields[1].help_key.as_deref()
        ),
        (None, None)
    );
}

#[test]
fn unsupported_shapes_fail_to_compile() {
    let cases: [(DeriveInput, &str); 13] = [
        (
            parse_quote! { #[settings(label = "Billing", label_key = "billing")] struct Billing { on: bool } },
            "either label",
        ),
        (
            parse_quote! { struct Billing { #[settings(label = "On", label_key = "on")] on: bool } },
            "either label",
        ),
        (
            parse_quote! { struct Billing { #[settings(help = "On", help_key = "on-help")] on: bool } },
            "either help",
        ),
        (
            parse_quote! { struct Billing { #[settings(label_key = "trial days")] on: bool } },
            "a message key starts with a letter",
        ),
        (
            parse_quote! { struct Billing { #[serde(skip)] cache: String } },
            "add #[settings(skip)]",
        ),
        (
            parse_quote! { struct Billing { #[serde(skip_serializing_if = "Option::is_none")] note: Option<String> } },
            "add #[settings(skip)]",
        ),
        (
            parse_quote! { struct Plans { plans: Vec<String> } },
            "mark other fields #[settings(skip)]",
        ),
        (parse_quote! { struct Pair(u32, u32); }, "named fields"),
        (
            parse_quote! { struct Generic<T> { value: T } },
            "generic parameters",
        ),
        (
            parse_quote! { struct WithWhere where i32: Copy { on: bool } },
            "where clauses",
        ),
        (
            parse_quote! { #[settings(name = "Billing")] struct Billing { on: bool } },
            "a-z, 0-9",
        ),
        (
            parse_quote! { #[serde(rename_all = "camelCase")] struct Billing { trial_days: u32 } },
            "remove serde rename",
        ),
        (
            parse_quote! { struct Billing { #[settings(color = "red")] on: bool } },
            "unsupported #[settings] argument",
        ),
    ];
    for (input, expected) in cases {
        let message = error(input);
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn identifiers_turn_into_names_and_labels() {
    assert_eq!(snake("Mail"), "mail");
    assert_eq!(snake("SiteBranding2"), "site_branding2");
    assert_eq!(humanize("max_upload_mb"), "Max upload mb");
    assert_eq!(humanize(""), "");
}

#[test]
fn expands_with_facade_and_plugins_roots() {
    let input: DeriveInput = parse_quote! {
        struct Mail { enabled: bool }
    };
    let facade = expand(&input, &quote!(::kxed::plugins::settings))
        .unwrap()
        .to_string();
    assert!(facade.contains("impl :: kxed :: plugins :: settings :: SettingsGroup for Mail"));
    assert!(
        facade.contains(":: kxed :: plugins :: settings :: __private :: inventory :: submit !")
    );

    let direct = expand(&input, &quote!(::kxed_plugins::settings))
        .unwrap()
        .to_string();
    assert!(direct.contains("impl :: kxed_plugins :: settings :: SettingsGroup for Mail"));
    assert!(direct.contains(":: kxed_plugins :: settings :: __private :: inventory :: submit !"));
}

#[test]
fn serde_default_named_skip_or_rename_and_raw_field_names_are_accepted() {
    let input: DeriveInput = parse_quote! {
        struct Mail {
            #[serde(default = "skip_default")]
            enabled: bool,
            #[serde(default = "rename_default")]
            r#type: String,
        }
    };
    let group = parse(&input).expect("default fn named skip/rename must not be misclassified");
    assert_eq!(group.fields.len(), 2);
    assert_eq!(group.fields[0].name, "enabled");
    assert_eq!(group.fields[1].name, "type");
}
