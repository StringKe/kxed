use crate::sdui::menu::contract::{CLASSES, PARTS, SIZES};
use crate::sdui::menu::{Menu, MenuItem};
use crate::sdui::{Action, Link, PostForm};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// 取值 `overwrite` 时先把生成结果写进前端目录，再照常比对。
const MODE: &str = "KXED_TEST_LIVECELL_CONTRACT";
const TYPESCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/web/src/components/menu/contract.ts"
);

fn push_names<'a>(
    out: &mut String,
    constant: &str,
    union: &str,
    names: impl Iterator<Item = (&'a str, &'a str)>,
) {
    writeln!(out, "\nexport const {constant} = {{").unwrap();
    for (key, value) in names {
        writeln!(out, "  {key}: '{value}',").unwrap();
    }
    writeln!(
        out,
        "}} as const\nexport type {union} = (typeof {constant})[keyof typeof {constant}]"
    )
    .unwrap();
}

fn typescript() -> String {
    let mut out = String::from(
        "// 由 crates/livecell/src/sdui/menu/contract.rs 生成，不要手改；改了那边之后运行 KXED_TEST_LIVECELL_CONTRACT=overwrite cargo test --locked -p kxed-livecell --all-features --lib menu::tests::contract。\n",
    );
    let classes = CLASSES.iter().map(|class| {
        let key = class.strip_prefix("kxed-menu-").unwrap_or("root");
        (key, *class)
    });
    push_names(&mut out, "MENU_CLASS", "MenuClass", classes);
    push_names(&mut out, "MENU_PART", "MenuPart", PARTS.into_iter());
    let sizes = SIZES.iter().map(|size| (size.name(), size.name()));
    push_names(&mut out, "MENU_SIZE", "MenuSize", sizes);
    out
}

#[test]
fn the_generated_typescript_matches_the_rust_names() {
    let expected = typescript();
    if std::env::var(MODE).is_ok_and(|mode| mode == "overwrite") {
        std::fs::write(TYPESCRIPT, &expected).expect("write contract.ts");
    }
    let committed = std::fs::read_to_string(TYPESCRIPT).expect("read contract.ts");
    assert_eq!(
        committed, expected,
        "contract.ts is stale; run the command in its first line"
    );
}

/// 用到全部部件的菜单渲染出来的菜单类名恰好是名单里的那些：漏登记和多登记都会失败。
#[test]
fn a_menu_with_every_part_renders_exactly_the_contract_names() {
    let html = Menu::make("More")
        .group(
            "Order",
            [MenuItem::link(Link::make("Open", "/orders/7")).shortcut("Control+O")],
        )
        .divider()
        .submenu(
            "Move to",
            [MenuItem::action(Action::make("archive").label("Archive"))],
        )
        .post_form(PostForm::make("Sign out", "/account/logout"))
        .render_to_string();
    let rendered: BTreeSet<&str> = html
        .split(" class=\"")
        .skip(1)
        .flat_map(|rest| rest.split('"').next().unwrap_or("").split_whitespace())
        .filter(|class| *class == "kxed-menu" || class.starts_with("kxed-menu-"))
        .collect();
    assert_eq!(rendered, BTreeSet::from(CLASSES), "{html}");
    for (part, name) in PARTS {
        assert!(
            html.contains(&format!(" {name}=\"\"")) || html.contains(&format!(" x-ref=\"{name}\"")),
            "{part}: {html}"
        );
    }
}
