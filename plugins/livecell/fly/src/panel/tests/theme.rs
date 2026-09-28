use crate::ADMIN_STYLE;
use kxed_livecell_sdui::Assets;

#[test]
fn the_admin_theme_sets_the_gauge_and_semi_circle_variables_sdui_reads() {
    let assets = Assets::default().styles([ADMIN_STYLE]);
    let css = assets.file("admin.css").expect("admin theme");
    for variable in [
        "--kxed-gauge-rail",
        "--kxed-gauge-ink",
        "--kxed-gauge-axis",
        "--kxed-gauge-linecap",
        "--kxed-semi-circle-rail",
        "--kxed-semi-circle-label",
        "--kxed-semi-circle-linecap",
    ] {
        assert!(css.contains(&format!("{variable}:")), "{variable}");
    }
}
