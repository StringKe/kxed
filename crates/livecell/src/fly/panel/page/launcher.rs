use crate::sdui::Viewer;

/// 将应用切换器 URL 中的 `{scheme}` 与 `{host}` 占位符展开为当前请求的协议与主机。
pub(in crate::fly::panel) fn resolve_app_launcher_url(
    raw: &str,
    viewer: Option<&Viewer>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (needs_host, needs_scheme) = (
        trimmed.contains("{host}"),
        trimmed.starts_with("{scheme}://"),
    );
    if !needs_host && !needs_scheme {
        return Some(trimmed.to_owned());
    }
    let viewer = viewer?;
    let mut expanded = match trimmed.strip_prefix("{scheme}://") {
        Some(rest) => format!("{}://{rest}", viewer.request_scheme().unwrap_or("http")),
        None => trimmed.to_owned(),
    };
    if needs_host {
        let host = viewer.request_host()?;
        let formatted = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        expanded = expanded.replacen("{host}", &formatted, 1);
    }
    (!expanded.contains('{') && !expanded.contains('}')).then_some(expanded)
}
