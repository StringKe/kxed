//! 服务端 SSR 与浏览器水合共享的同构注释锚点协议常量。

pub const TEXT_START: &str = "<!--kx:t-->";
pub const TEXT_END: &str = "<!--/kx:t-->";

pub const BLOCK_START_PREFIX: &str = "<!--kx:b:";
pub const BLOCK_END_PREFIX: &str = "<!--/kx:b:";

pub const KEYED_START_PREFIX: &str = "<!--kx:k:";
pub const KEYED_END_PREFIX: &str = "<!--/kx:k:";

pub const COMMENT_SUFFIX: &str = "-->";

pub const HYDRATE_SCRIPT_TYPE: &str = "application/json";
pub const HYDRATE_SCRIPT_ATTR: &str = "data-kx-hydrate";
