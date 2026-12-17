//! 弹窗关着时只渲染外壳与开合 input；断言面板文案的用例用这里的 marker 把弹窗记为打开。

use crate::LiveTest;

const MODEL: &str = "data-livecell-model=\"";

/// html 里各弹窗开合 input 的 `field:$ui:modal:<key>` marker，只保留 key 含 `needle` 的。
pub(super) fn markers(html: &str, needle: &str) -> Vec<String> {
    html.split(MODEL)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|marker| marker.starts_with("field:$ui:modal:") && marker.contains(needle))
        .map(str::to_owned)
        .collect()
}

/// 把 `markers(html, needle)` 里的弹窗全部记为打开，返回打开后的 html。
pub(super) async fn open_all(page: &mut LiveTest<'_>, needle: &str) -> String {
    for marker in markers(page.html(), needle) {
        page.set(marker, true);
    }
    page.sync().await.expect("open modals");
    page.html().to_owned()
}
