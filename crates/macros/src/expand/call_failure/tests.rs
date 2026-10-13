use super::display::positional_to_bound;
use super::parse::parse_variant;
use super::{generate, Class, Outcome, SideEffectShape};
use quote::quote;
use syn::{parse_quote, DeriveInput, Variant};

fn declared(variant: Variant) -> (String, Class, bool) {
    match parse_variant(&variant).expect("variant parses") {
        Outcome::Declared {
            code,
            class,
            executed,
            ..
        } => (code.value(), class, executed),
        Outcome::Transparent { .. } => panic!("expected a declared outcome"),
    }
}

/// 业务错误是函数执行后的结局：缺省 `settled` 且可能已执行，只有显式声明才改成未执行。
#[test]
fn may_have_executed_follows_the_class_unless_a_settled_variant_says_otherwise() {
    let cases: [(Variant, Class, bool); 5] = [
        (
            parse_quote!(
                #[call_failure(code = "sold_out")]
                SoldOut
            ),
            Class::Settled,
            true,
        ),
        (
            parse_quote!(
                #[call_failure(code = "bad", executed = false)]
                Bad(u8)
            ),
            Class::Settled,
            false,
        ),
        (
            parse_quote!(
                #[call_failure(code = "busy", class = not_executed)]
                Busy
            ),
            Class::NotExecuted,
            false,
        ),
        (
            parse_quote!(
                #[call_failure(code = "lost", class = indeterminate)]
                Lost { at: u64 }
            ),
            Class::Indeterminate,
            true,
        ),
        (
            parse_quote!(
                #[call_failure(code = "done", class = settled, executed = true)]
                Done
            ),
            Class::Settled,
            true,
        ),
    ];
    for (variant, class, executed) in cases {
        let (_, parsed_class, parsed_executed) = declared(variant);
        assert!(parsed_class == class && parsed_executed == executed);
    }
}

#[test]
fn contradictory_or_incomplete_declarations_are_rejected() {
    let rejected: [Variant; 16] = [
        parse_quote!(
            #[call_failure(code = "x", class = not_executed, status = 404)]
            Resendable
        ),
        parse_quote!(
            #[call_failure(code = "x", status = 503)]
            SettledUnavailable
        ),
        parse_quote!(
            #[call_failure(code = "x", class = indeterminate, status = 503)]
            UnknownUnavailable
        ),
        parse_quote!(
            #[call_failure(code = "x", status = 99)]
            TooSmall
        ),
        parse_quote!(
            #[call_failure(code = "x", status = 1000)]
            TooLarge
        ),
        parse_quote!(
            #[call_failure(transparent, status = 500)]
            StatusThrough(u8)
        ),
        parse_quote!(Missing),
        parse_quote!(
            #[call_failure(class = settled)]
            NoCode
        ),
        parse_quote!(
            #[call_failure(code = "Upper")]
            Upper
        ),
        parse_quote!(
            #[call_failure(code = "x", class = not_executed, executed = true)]
            Ran
        ),
        parse_quote!(
            #[call_failure(code = "x", class = indeterminate, executed = false)]
            Unknown
        ),
        parse_quote!(
            #[call_failure(transparent)]
            Two(u8, u8)
        ),
        parse_quote!(
            #[call_failure(transparent, code = "x")]
            Coded(u8)
        ),
        parse_quote!(
            #[call_failure(code = "x", from)]
            Plain(u8)
        ),
        parse_quote!(
            #[call_failure(transparent, message = "x")]
            MessageThrough(u8)
        ),
        parse_quote!(
            #[call_failure(code = "x", message = "a", message = "b")]
            Twice
        ),
    ];
    for variant in rejected {
        let name = variant.ident.to_string();
        assert!(
            parse_variant(&variant).is_err(),
            "{name} should be rejected"
        );
    }
}

#[test]
fn transparent_delegates_to_the_single_field_by_name_or_position() {
    let tuple: Variant = parse_quote!(
        #[call_failure(transparent, from)]
        Dispatch(DispatchError)
    );
    let named: Variant = parse_quote!(
        #[call_failure(transparent)]
        Store { error: StoreError }
    );
    for (variant, expected, from) in [(tuple, "0", true), (named, "error", false)] {
        let Outcome::Transparent {
            member,
            from: parsed,
            ..
        } = parse_variant(&variant).expect("parses")
        else {
            panic!("expected a transparent outcome");
        };
        assert_eq!(quote!(#member).to_string(), expected);
        assert_eq!(parsed, from);
    }
}

fn status_of(variant: Variant) -> (Option<u16>, bool) {
    match parse_variant(&variant).expect("variant parses") {
        Outcome::Declared {
            status,
            explicit_status,
            ..
        } => (status, explicit_status),
        Outcome::Transparent { .. } => panic!("expected a declared outcome"),
    }
}

/// 只有 `not_executed` 映射到 503，且无需声明；其余分类只用显式写下的状态码。
#[test]
fn status_is_declared_except_for_resendable_variants() {
    let cases: [(Variant, Option<u16>, bool); 4] = [
        (
            parse_quote!(
                #[call_failure(code = "x", status = 422)]
                Blocked
            ),
            Some(422),
            true,
        ),
        (
            parse_quote!(
                #[call_failure(code = "x", class = indeterminate, status = 504)]
                Lost
            ),
            Some(504),
            true,
        ),
        (
            parse_quote!(
                #[call_failure(code = "x", class = not_executed)]
                Busy
            ),
            Some(503),
            false,
        ),
        (
            parse_quote!(
                #[call_failure(code = "x")]
                Plain
            ),
            None,
            false,
        ),
    ];
    for (variant, status, explicit) in cases {
        assert_eq!(status_of(variant), (status, explicit));
    }
}

fn expand(input: DeriveInput) -> syn::Result<String> {
    generate(&input, &quote!(::kxed)).map(|tokens| tokens.to_string())
}

#[test]
fn status_and_message_generate_conversion_and_display_only_when_declared() {
    let bare = expand(parse_quote! {
        enum Bare {
            #[call_failure(code = "x")]
            Plain,
        }
    })
    .expect("expands");
    assert!(!bare.contains("From < Bare > for :: kxed :: AppErr"));
    assert!(!bare.contains(":: core :: fmt :: Display for Bare"));
    let full = expand(parse_quote! {
        enum Full {
            #[call_failure(code = "x", status = 404, message = "missing {0}")]
            Missing(String),
            #[call_failure(code = "y", class = not_executed, message = "busy")]
            Busy,
            #[call_failure(transparent, from)]
            Dispatch(DispatchError),
        }
    })
    .expect("expands");
    assert!(full.contains("From < Full > for :: kxed :: AppErr"));
    assert!(full.contains("__from_derived_failure (& __failure , 404u16)"));
    assert!(full.contains("__from_derived_failure (& __failure , 503u16)"));
    assert!(full.contains(":: core :: fmt :: Display for Full"));
}

/// 写了一处就要求全部变体都写，避免某个变体悄悄落到缺省值。
#[test]
fn a_partial_status_or_message_set_is_rejected() {
    let partial_status = expand(parse_quote! {
        enum PartialStatus {
            #[call_failure(code = "x", status = 404)]
            Missing,
            #[call_failure(code = "y")]
            Unlabelled,
        }
    });
    let partial_message = expand(parse_quote! {
        enum PartialMessage {
            #[call_failure(code = "x", message = "missing")]
            Missing,
            #[call_failure(code = "y")]
            Unlabelled,
        }
    });
    assert!(partial_status.is_err() && partial_message.is_err());
}

fn side_effect_shape(variant: Variant) -> syn::Result<Option<SideEffectShape>> {
    parse_variant(&variant).map(|outcome| match outcome {
        Outcome::Declared {
            after_side_effect, ..
        } => after_side_effect,
        Outcome::Transparent { .. } => None,
    })
}

/// `after_side_effect` 只落在 indeterminate 的单元变体或唯一字段是 `SideEffectFailure` 的变体上，每个枚举至多一个。
#[test]
fn after_side_effect_marks_one_indeterminate_variant_of_an_accepted_shape() {
    let unit = side_effect_shape(parse_quote!(
        #[call_failure(code = "x", class = indeterminate, after_side_effect)]
        Interrupted
    ));
    let field = side_effect_shape(parse_quote!(
        #[call_failure(code = "x", class = indeterminate, status = 500, after_side_effect)]
        Interrupted(kxed::error::SideEffectFailure)
    ));
    assert_eq!(unit.unwrap(), Some(SideEffectShape::Unit));
    assert_eq!(field.unwrap(), Some(SideEffectShape::Field));
    let rejected: [Variant; 5] = [
        parse_quote!(
            #[call_failure(code = "x", after_side_effect)]
            Settled
        ),
        parse_quote!(
            #[call_failure(code = "x", class = not_executed, after_side_effect)]
            Busy
        ),
        parse_quote!(
            #[call_failure(code = "x", class = indeterminate, after_side_effect)]
            Other(String)
        ),
        parse_quote!(
            #[call_failure(code = "x", class = indeterminate, after_side_effect)]
            Named {
                failure: SideEffectFailure
            }
        ),
        parse_quote!(
            #[call_failure(transparent, after_side_effect)]
            Through(SideEffectFailure)
        ),
    ];
    for variant in rejected {
        let name = variant.ident.to_string();
        assert!(
            side_effect_shape(variant).is_err(),
            "{name} should be rejected"
        );
    }
    let twice = expand(parse_quote! {
        enum Twice {
            #[call_failure(code = "x", class = indeterminate, after_side_effect)]
            First,
            #[call_failure(code = "y", class = indeterminate, after_side_effect)]
            Second,
        }
    });
    assert!(twice.is_err());
}

#[test]
fn positional_fields_are_rewritten_to_their_bindings() {
    assert_eq!(
        positional_to_bound("{0} of {1:?} {{0}} {name}"),
        "{_0} of {_1:?} {{0}} {name}"
    );
}
