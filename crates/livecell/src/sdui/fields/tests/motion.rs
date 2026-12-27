use super::size::boxed;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Autocomplete, AutocompleteOption, Cascader, DatePicker, TreeNode, TreeSelect, TreeState,
    render_to_string,
};

fn panel_tag<'a>(html: &'a str, class: &str) -> &'a str {
    let at = html
        .find(&format!("class=\"{class}"))
        .unwrap_or_else(|| panic!("{class} in {html}"));
    let start = html[..at].rfind('<').expect("panel tag start");
    let end = at + html[at..].find('>').expect("panel tag end");
    &html[start..end]
}

#[test]
fn dropdown_panels_open_instantly_and_the_calendar_fades() {
    let tree = TreeState::new("folders", Vec::<TreeNode>::new());
    let panels = [
        (
            "kxed-picker-popup",
            // 没有建议项的浮层带 `hidden` 收起。
            boxed(Autocomplete::make("city").suggestions([AutocompleteOption::new("Harbin")])),
            false,
        ),
        ("kxed-picker-popup", boxed(Cascader::make("region")), false),
        (
            "kxed-tree-select-panel",
            boxed(TreeSelect::make("folder", &tree)),
            false,
        ),
        (
            "kxed-calendar",
            boxed(DatePicker::make("due").calendar()),
            true,
        ),
    ];
    for (class, field, fades) in panels {
        let html = render_to_string(|sink| field.render_schema(&ClosureCtx::empty(), sink));
        let tag = panel_tag(&html, class);
        assert!(tag.contains("x-show=\"open\""), "{tag}");
        assert_eq!(
            tag.contains("x-transition:enter=\"kxed-motion-pop-enter\""),
            fades,
            "{tag}"
        );
        assert_eq!(
            tag.contains("x-transition:leave=\"kxed-motion-pop-leave\""),
            fades,
            "{tag}"
        );
        assert!(!tag.contains(" hidden"), "{tag}");
        crate::sdui::csp_subset::assert_csp_subset(&html);
    }
}
