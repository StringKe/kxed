//! 扇区图与仪表盘的合同：几何边界、aria、颜色取值与文本转义。

mod gauge;
mod pie;

fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}
