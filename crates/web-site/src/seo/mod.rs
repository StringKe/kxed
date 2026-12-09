//! SEO / AIO / GEO HTTP 原语：`robots.txt`、`llms.txt`、`X-Robots-Tag` 与 SPA `<head>` 注入。

mod llms;
mod robots;
#[cfg(test)]
mod tests;
mod x_robots;

pub use llms::weak_blake3_etag as weak_blake3_etag_bytes;
pub use llms::{
    llms_response, strip_html_comments, EtaggedMarkdown, LlmsLink, LlmsSection, LlmsTxt,
};
pub use robots::{RobotsTxt, AI_SEARCH_BOTS, AI_TRAINING_BOTS};
pub use x_robots::{XRobotsTag, XRobotsTagLayer, XRobotsTagService};
