//! 403、404、500 的整页插画：同一个浏览器窗口加一枚各自的主体，线条与填充只取 `currentcolor`，语义色由结果页的 `--kxed-role` 提供，明暗主题与换色都不需要第二份图。

use super::ResultStatus;
use crate::sdui::PreEscaped;

const SOFT: &str = "fill=\"currentcolor\" fill-opacity=\"0.14\"";
const DOT: &str = "fill=\"currentcolor\" stroke=\"none\"";

fn frame() -> String {
    format!(
        concat!(
            "<ellipse {soft} stroke=\"none\" cx=\"100\" cy=\"126\" rx=\"64\" ry=\"7\"/>",
            "<rect class=\"kxed-art-pane\" x=\"36\" y=\"14\" width=\"128\" height=\"96\" rx=\"10\"/>",
            "<path d=\"M36 38 H164\"/>",
            "<circle {dot} cx=\"48\" cy=\"26\" r=\"2.5\"/>",
            "<circle {dot} cx=\"58\" cy=\"26\" r=\"2.5\"/>",
            "<circle {dot} cx=\"68\" cy=\"26\" r=\"2.5\"/>",
            "<circle cx=\"20\" cy=\"46\" r=\"4\"/>",
            "<path d=\"M180 30 H190 M185 25 V35\"/>",
        ),
        soft = SOFT,
        dot = DOT,
    )
}

fn subject(status: ResultStatus) -> Option<String> {
    let body = match status {
        ResultStatus::Forbidden => format!(
            concat!(
                "<rect {soft} x=\"78\" y=\"66\" width=\"44\" height=\"34\" rx=\"7\"/>",
                "<path d=\"M86 66 V58 a14 14 0 0 1 28 0 V66\"/>",
                "<circle {dot} cx=\"100\" cy=\"80\" r=\"4\"/>",
                "<path d=\"M100 84 V91\"/>",
            ),
            soft = SOFT,
            dot = DOT,
        ),
        ResultStatus::NotFound => format!(
            concat!(
                "<circle {soft} cx=\"94\" cy=\"68\" r=\"20\"/>",
                "<path stroke-width=\"4\" d=\"M109 83 L126 100\"/>",
                "<path d=\"M88 62 a6 6 0 1 1 9 5 c-2 1.5 -3 2.5 -3 5\"/>",
                "<circle {dot} cx=\"94\" cy=\"79\" r=\"1.8\"/>",
            ),
            soft = SOFT,
            dot = DOT,
        ),
        ResultStatus::ServerError => {
            format!("<path {SOFT} d=\"M108 46 L84 78 H100 L92 102 L118 68 H102 Z\"/>")
        }
        ResultStatus::Warning => format!(
            concat!(
                "<circle {soft} cx=\"100\" cy=\"74\" r=\"22\"/>",
                "<path d=\"M100 62 V75 L109 80\"/>",
            ),
            soft = SOFT,
        ),
        _ => return None,
    };
    Some(body)
}

pub(super) fn art(status: ResultStatus) -> Option<PreEscaped<String>> {
    let body = subject(status)?;
    let frame = frame();
    Some(PreEscaped(format!(
        "<svg class=\"kxed-result-art\" viewBox=\"0 0 200 140\" xmlns=\"http://www.w3.org/2000/svg\" fill=\"none\" stroke=\"currentcolor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{frame}{body}</svg>"
    )))
}
