//! 演示图片库：`/media/products/<n>.svg` 生成一张纯色商品占位图，商品主图从这 12 张里选。
//! 图片匿名可读，不经认证；编号越界是 404。

use crate::seed::catalog::IMAGES;
use kxed::axum::extract::Path;
use kxed::axum::http::{header, StatusCode};
use kxed::axum::response::{IntoResponse, Response};

pub const ROUTE: &str = "/media/products/{file}";

const PALETTE: [(&str, &str); 12] = [
    ("#228be6", "耳机"),
    ("#15aabf", "音箱"),
    ("#12b886", "手环"),
    ("#40c057", "充电"),
    ("#82c91e", "数据线"),
    ("#fab005", "键盘"),
    ("#fd7e14", "鼠标"),
    ("#fa5252", "手机壳"),
    ("#e64980", "手表"),
    ("#be4bdb", "支架"),
    ("#7950f2", "配件"),
    ("#4c6ef5", "数码"),
];

pub fn url(number: u32) -> String {
    format!("/media/products/{number}.svg")
}

/// 种子商品的主图：取名字与类目对应的那张，「充电器」对「充电」，其余落到「数码」。
pub fn for_category(category: &str) -> String {
    let at = PALETTE
        .iter()
        .position(|(_, label)| category.starts_with(label))
        .unwrap_or(PALETTE.len() - 1);
    url(at as u32 + 1)
}

/// 图片库里每张图的名字，给商品主图的下拉选项。
pub fn library() -> Vec<(String, String)> {
    (1..=IMAGES)
        .map(|number| {
            (
                url(number),
                format!("{} {number:02}", PALETTE[number as usize - 1].1),
            )
        })
        .collect()
}

pub async fn product_image(Path(file): Path<String>) -> Response {
    let number = file
        .strip_suffix(".svg")
        .and_then(|stem| stem.parse::<u32>().ok());
    let Some((color, label)) = number
        .filter(|n| (1..=IMAGES).contains(n))
        .map(|n| PALETTE[n as usize - 1])
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 160 160\"><rect width=\"160\" height=\"160\" rx=\"16\" fill=\"{color}\"/><text x=\"80\" y=\"92\" font-size=\"28\" text-anchor=\"middle\" fill=\"#fff\" font-family=\"sans-serif\">{label}</text></svg>"
    );
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        body,
    )
        .into_response()
}
