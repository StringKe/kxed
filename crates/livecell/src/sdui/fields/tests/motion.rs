use super::size::boxed;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    render_to_string, Autocomplete, Cascader, DatePicker, TreeNode, TreeSelect, TreeState,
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
fn dropdown_panels_open_with_x_show_and_the_slide_class_pair() {
    let tree = TreeState::new("folders", Vec::<TreeNode>::new());
    let panels = [
        ("kxed-picker-popup", boxed(Autocomplete::make("city"))),
        ("kxed-picker-popup", boxed(Cascader::make("region"))),
        (
            "kxed-tree-select-panel",
            boxed(TreeSelect::make("folder", &tree)),
        ),
        ("kxed-calendar", boxed(DatePicker::make("due").calendar())),
    ];
    for (class, field) in panels {
        let html = render_to_string(|sink| field.render_schema(&ClosureCtx::empty(), sink));
        let tag = panel_tag(&html, class);
        assert!(tag.contains("x-show=\"open\""), "{tag}");
        assert!(
            tag.contains("x-transition:enter=\"kxed-motion-slide-enter\""),
            "{tag}"
        );
        assert!(
            tag.contains("x-transition:leave=\"kxed-motion-slide-leave\""),
            "{tag}"
        );
        assert!(!tag.contains(" hidden"), "{tag}");
        crate::sdui::csp_subset::assert_csp_subset(&html);
    }
}
