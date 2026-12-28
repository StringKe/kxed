use crate::code_shape::css_contract;

const CONTRACT: &str = "// 生成。\n\nexport const MENU_CLASS = {\n  root: 'kxed-menu',\n  panel: 'kxed-menu-panel',\n} as const\nexport type MenuClass = (typeof MENU_CLASS)[keyof typeof MENU_CLASS]\n\nexport const MENU_SIZE = {\n  sm: 'sm',\n  md: 'md',\n} as const\n";

fn failures(style: &str) -> Vec<String> {
    css_contract::failures(&|name| {
        Some(if name.ends_with(".ts") {
            CONTRACT.to_owned()
        } else {
            style.to_owned()
        })
    })
}

#[test]
fn styles_that_use_every_contract_name_pass() {
    let style = ".kxed-menu {\n  &:hover > .kxed-menu-panel[data-kxed-size=\"md\"] {\n    gap: var(--kxed-menu-row);\n  }\n}\n.kxed-timezone-option, .kxed-menus { gap: 0; }\n";
    let found = failures(style);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn unknown_classes_and_sizes_are_rejected_at_their_line() {
    let found = failures(
        ".kxed-menu { gap: 0; }\n.kxed-menu-panel,\n.kxed-menu-pannel { gap: 0; }\n.kxed-menu[data-kxed-size=\"xxl\"] { gap: 0; }\n",
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].contains("menu.css:2: `.kxed-menu-pannel`"),
        "{found:?}"
    );
    assert!(found[1].contains("menu.css:4: size `xxl`"), "{found:?}");
}

/// 注释里提到的类名不算有样式。
#[test]
fn a_contract_name_without_a_rule_is_rejected() {
    let found = failures("/* .kxed-menu-panel { } */\n.kxed-menu { gap: 0; }\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`.kxed-menu-panel`"), "{found:?}");
}

#[test]
fn a_missing_file_is_rejected() {
    assert_eq!(css_contract::failures(&|_| None).len(), 1);
}
