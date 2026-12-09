use super::attrs::default_text;
use crate::support::doc::{doc_lines, split_doc};
use super::generate;
use super::rules::{is_path_segment, kebab};
use quote::quote;
use syn::{parse_quote, DeriveInput};

fn error(input: DeriveInput) -> String {
    generate(&input, &quote!(::kxed_core))
        .expect_err("the declaration is rejected")
        .to_string()
}

#[test]
fn path_segments_match_the_core_rule() {
    for segment in ["task", "dead-letters", "v2"] {
        assert!(is_path_segment(segment), "{segment}");
    }
    for segment in ["", "Task", "dead_letters", "-x", "x-", "a--b", "2fa"] {
        assert!(!is_path_segment(segment), "{segment}");
    }
    assert_eq!(kebab("dry_run"), "dry-run");
}

#[test]
fn the_first_doc_paragraph_is_about_and_the_rest_is_long_about() {
    let input: DeriveInput = parse_quote! {
        #[doc = " 重放一张订单的死信。"]
        #[doc = " 第二行。"]
        #[doc = ""]
        #[doc = " 详细说明。"]
        #[doc = ""]
        #[doc = " 第二段。"]
        struct Replay;
    };
    let (about, long_about) = split_doc(&doc_lines(&input.attrs));
    assert_eq!(about, "重放一张订单的死信。\n第二行。");
    assert_eq!(long_about, "详细说明。\n\n第二段。");
    assert_eq!(split_doc(&[]), (String::new(), String::new()));
}

#[test]
fn defaults_are_the_literal_text() {
    let cases: [(syn::Expr, &str); 5] = [
        (parse_quote!(64), "64"),
        (parse_quote!(64usize), "64"),
        (parse_quote!("pending"), "pending"),
        (parse_quote!(-1), "-1"),
        (parse_quote!(0.5), "0.5"),
    ];
    for (expr, text) in cases {
        assert_eq!(default_text(&expr).unwrap(), text);
    }
    assert!(default_text(&parse_quote!(LIMIT)).is_err());
}

#[test]
fn a_declaration_using_every_argument_form_expands() {
    let input: DeriveInput = parse_quote! {
        /// 重放。
        #[command(name = "orders retry", destructive, owners = [Billing, Archive], about = "Replay", long_about = "More.")]
        struct Replay {
            /// 订单号
            order: u64,
            #[arg(long, short, default = 64, range = 1..=256, help = "Rows per page")]
            limit: usize,
            #[arg(long, range = -5..)]
            offset: Option<i64>,
            dry_run: bool,
            #[arg(long, conflicts_with = "order")]
            tags: Vec<String>,
        }
    };
    if let Err(error) = generate(&input, &quote!(::kxed_core)) {
        panic!("{error}");
    }
}

#[test]
fn the_owner_list_is_spelled_like_config_and_plugin_is_refused() {
    let rejected = error(parse_quote! {
        #[command(name = "orders retry", plugin = Billing)]
        struct Replay;
    });
    assert!(rejected.contains("owners = [P]"), "{rejected}");
}

/// 全局选项名只约束长名：位置参数没有长名，字段叫 `json`、`force` 也不会与全局选项撞。
#[test]
fn positionals_may_reuse_global_option_words_and_either_or_is_declared() {
    let input: DeriveInput = parse_quote! {
        #[command(name = "orders purge", destructive)]
        struct Purge {
            #[arg(required_unless = "all")]
            force: Vec<String>,
            #[arg(conflicts_with = "force")]
            all: bool,
        }
    };
    let expanded = match generate(&input, &quote!(::kxed_core)) {
        Ok(tokens) => tokens.to_string(),
        Err(error) => panic!("{error}"),
    };
    assert!(expanded.contains("require_unless"), "{expanded}");
    assert!(expanded.contains("assert_names"), "{expanded}");

    let cases: [(DeriveInput, &str); 3] = [
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(required_unless = "b")]
                    a: u8,
                    b: bool,
                }
            ),
            "needs an Option or Vec field",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long, required, required_unless = "b")]
                    a: Vec<u8>,
                    b: bool,
                }
            ),
            "both required and required_unless",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(required_unless = "missing")]
                    a: Vec<u8>,
                }
            ),
            "not another field",
        ),
    ];
    for (input, message) in cases {
        let error = error(input);
        assert!(error.contains(message), "{message} in {error}");
    }
}

#[test]
fn ranges_take_number_literals_on_value_fields() {
    let cases: [(DeriveInput, &str); 3] = [
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long, range = 1..=MAX)]
                    a: u8,
                }
            ),
            "range takes number literals",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long, range = ..)]
                    a: u8,
                }
            ),
            "range takes number literals",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(range = 0..=1)]
                    a: bool,
                }
            ),
            "is a flag",
        ),
    ];
    for (input, message) in cases {
        let error = error(input);
        assert!(error.contains(message), "{message} in {error}");
    }
}

#[test]
fn path_and_option_names_are_checked() {
    let cases: [(DeriveInput, &str); 8] = [
        (
            parse_quote!(
                #[command(name = "Orders")]
                struct A;
            ),
            "lowercase kebab-case",
        ),
        (
            parse_quote!(
                #[command(name = "serve now")]
                struct A;
            ),
            "cannot start with `serve`",
        ),
        (
            parse_quote!(
                struct A;
            ),
            "needs the command path",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long)]
                    json: bool,
                }
            ),
            "global option",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(short)]
                    verbose_mode: bool,
                }
            ),
            "-v is reserved",
        ),
        (
            parse_quote!(
                #[command(name = "a", destructive)]
                struct A {
                    force: bool,
                }
            ),
            "gets --force",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long = "x")]
                    a: u8,
                    #[arg(long = "x")]
                    b: u8,
                }
            ),
            "both use --x",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(requires = "missing")]
                    a: Option<u8>,
                }
            ),
            "not another field",
        ),
    ];
    for (input, message) in cases {
        let error = error(input);
        assert!(error.contains(message), "{message} in {error}");
    }
}

#[test]
fn field_shapes_and_positions_are_checked() {
    let cases: [(DeriveInput, &str); 6] = [
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    a: Option<u8>,
                    b: u8,
                }
            ),
            "required positional `b`",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    a: Vec<u8>,
                    b: Option<u8>,
                }
            ),
            "move the Vec field last",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(default = true)]
                    a: bool,
                }
            ),
            "is a flag",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A {
                    #[arg(long, default = 1)]
                    a: Option<u8>,
                }
            ),
            "always has a value",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A(u8);
            ),
            "named fields or a unit struct",
        ),
        (
            parse_quote!(
                #[command(name = "a")]
                struct A<T> {
                    a: T,
                }
            ),
            "non-generic",
        ),
    ];
    for (input, message) in cases {
        let error = error(input);
        assert!(error.contains(message), "{message} in {error}");
    }
}
