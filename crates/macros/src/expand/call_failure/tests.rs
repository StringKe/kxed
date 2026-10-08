use super::parse::parse_variant;
use super::{Class, Outcome};
use quote::quote;
use syn::{parse_quote, Variant};

fn declared(variant: Variant) -> (String, Class, bool) {
    match parse_variant(&variant).expect("variant parses") {
        Outcome::Declared {
            code,
            class,
            executed,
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
    let rejected: [Variant; 8] = [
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
