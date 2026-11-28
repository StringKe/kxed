use super::args::{
    parse_exclusive, parse_exclusive_policy, parse_template, Exclusive, ExclusivePolicy,
    EXCLUSIVE_FORM, UNIQUE_FORM,
};
use super::signature::inspect;
use super::unique::{parse_unique_until, UniqueUntil};
use proc_macro2::Span;
use syn::{parse_quote, ItemImpl, LitStr};

fn exclusive(template: &str) -> syn::Result<Exclusive> {
    parse_exclusive(LitStr::new(template, Span::call_site()))
}

fn fields(exclusive: &Exclusive) -> Vec<String> {
    exclusive.fields.iter().map(ToString::to_string).collect()
}

#[test]
fn exclusive_templates_name_each_field_once_and_keep_escaped_braces() {
    let account = exclusive("account:{account_id}:{region}:{account_id}").unwrap();
    assert_eq!(fields(&account), ["account_id", "region"]);
    let escaped = exclusive("{{batch}}:{id}").unwrap();
    assert_eq!(fields(&escaped), ["id"]);
    assert_eq!(escaped.key.value(), "{batch}:");
    let constant = exclusive("nightly-report").unwrap();
    assert!(constant.fields.is_empty());
    assert_eq!(constant.key.value(), "nightly-report");
    assert_eq!(constant.template.value(), "nightly-report");
}

#[test]
fn malformed_exclusive_templates_are_rejected_with_the_form_hint() {
    for template in [
        "",
        "account: {id}",
        "账户:{id}",
        "account:{id",
        "account}:{id}",
        "account:{}",
        "account:{1st}",
        "account:{a-b}",
    ] {
        match exclusive(template) {
            Ok(_) => panic!("{template:?} is accepted"),
            Err(error) => assert_eq!(error.to_string(), EXCLUSIVE_FORM, "{template:?}"),
        }
    }
}

#[test]
fn unique_templates_share_the_key_rules_and_name_their_own_form() {
    let template = |text: &str| parse_template(LitStr::new(text, Span::call_site()), UNIQUE_FORM);
    let order = template("order:{order_id}").unwrap();
    assert_eq!(fields(&order), ["order_id"]);
    assert_eq!(order.key.value(), "order:");
    let error = template("order: {order_id}").err().unwrap().to_string();
    assert_eq!(error, UNIQUE_FORM);
    assert!(error.contains("unique = \"order:{order_id}\""));
}

#[test]
fn unique_until_takes_started_or_finished() {
    let until = |text: &str| parse_unique_until(LitStr::new(text, Span::call_site()));
    assert_eq!(until("started").unwrap(), UniqueUntil::Started);
    assert_eq!(until("finished").unwrap().variant(), "UntilFinished");
    let error = until("processing").err().unwrap().to_string();
    assert!(error.contains("unique_until = \"started\""), "{error}");
}

#[test]
fn exclusive_policy_takes_queue_or_skip() {
    let mode = |text: &str| parse_exclusive_policy(LitStr::new(text, Span::call_site()));
    assert_eq!(mode("skip").unwrap(), ExclusivePolicy::Skip);
    assert_eq!(mode("queue").unwrap().variant(), "Queue");
    let error = mode("drop").err().unwrap().to_string();
    assert!(error.contains("exclusive_policy = \"skip\""), "{error}");
}

#[test]
fn only_a_normal_impl_that_writes_failed_declares_the_hook() {
    let hooked: ItemImpl = parse_quote! {
        impl NormalTask for Notify {
            async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
                Ok(())
            }
            async fn failed(self, _ctx: &TaskCtx, _failure: TaskFailure<AppErr>) {}
        }
    };
    assert!(inspect(&hooked).unwrap().failed_hook);
    let plain: ItemImpl = parse_quote! {
        impl NormalTask for Notify {
            async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
                Ok(())
            }
        }
    };
    assert!(!inspect(&plain).unwrap().failed_hook);
}
