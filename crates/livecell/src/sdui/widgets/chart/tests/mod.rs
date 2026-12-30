//! 扇区图、漏斗图、热力图、仪表盘与高级分析图谱（桑基、箱线、散点、自定义 ECharts）合同测试。

mod advanced;
mod data_table;
mod funnel;
mod gauge;
mod geometry;
mod heatmap;
mod number_format;
mod pie;

fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}

fn island_payload(html: &str) -> serde_json::Value {
    let tag_pos = html
        .find("data-livecell-island-payload=\"\"")
        .expect("island payload script");
    let start = html[tag_pos..].find('>').expect("opening tag close") + tag_pos + 1;
    let end = html[start..].find("</script>").expect("closing script");
    serde_json::from_str(&html[start..start + end]).expect("valid island json payload")
}

fn has_asset(assets: &crate::sdui::kxed_view::Assets, suffix: &str) -> bool {
    assets.items().iter().any(|asset| match asset {
        crate::sdui::ViewAsset::StyleSheet { href, .. } => href.ends_with(suffix),
        crate::sdui::ViewAsset::Script { src, .. } => src.ends_with(suffix),
        _ => false,
    })
}
