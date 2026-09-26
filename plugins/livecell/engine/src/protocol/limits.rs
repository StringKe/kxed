pub const PROTOCOL_VERSION: u16 = 1;
/// 与宿主 guard 名上限一致。
pub const MAX_GUARD_BYTES: usize = 32;
pub const MAX_CLIENT_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_BROWSER_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BROWSER_RESPONSE_CHUNKS: usize = 512;
pub const MAX_BROWSER_HTML_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_BROWSER_OPERATIONS: usize = 128;
pub const MAX_BROWSER_RETURNS: usize = 128;
pub const MAX_BROWSER_EFFECTS: usize = 256;
pub const MAX_BROWSER_ASSETS: usize = 128;
pub const MAX_BROWSER_DISPATCHES: usize = 256;
pub const MAX_BROWSER_DISPATCH_PARAMS: usize = 128;
pub const MAX_BROWSER_JSON_DEPTH: usize = 32;
pub const MAX_BROWSER_JSON_NODES: usize = 65_536;
pub const MAX_BROWSER_JSON_OBJECT_PROPERTIES: usize = 256;
pub const MAX_BROWSER_JSON_ARRAY_ITEMS: usize = 4_096;
pub const MAX_BROWSER_JSON_STRING_BYTES: usize = 1024 * 1024;
pub const MAX_BROWSER_WIRE_FIELD_BYTES: usize = 256;
pub const MAX_BROWSER_EFFECT_KIND_BYTES: usize = 64;
/// 携带完整 URL 的 client target 上限，remount 与 navigate 共用；组件内 target 名不适用。
pub const MAX_REMOUNT_TARGET_BYTES: usize = 2048;
pub const MAX_BROWSER_URL_BYTES: usize = 16 * 1024;
pub const MAX_BROWSER_ASSET_KEY_BYTES: usize = 1024;
pub const MAX_BROWSER_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
/// field path 的分段数上限，与 MAX_BROWSER_JSON_DEPTH 对齐：store 的层数不能超过响应侧允许的 JSON 深度。
pub const MAX_FIELD_PATH_SEGMENTS: usize = 32;
/// field path 里单个数组下标的上限，与 MAX_BROWSER_JSON_ARRAY_ITEMS 对齐。
pub const MAX_FIELD_INDEX: usize = 4_095;
/// 单次 field path 写入允许新建的数组元素总数：只限单点下标挡不住一条路径里的多段累计扩容。
pub const MAX_FIELD_PATH_GROWTH: usize = 4_096;
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 12 * 1024 * 1024;
pub const DEFAULT_MAX_HTML_BYTES: usize = MAX_BROWSER_HTML_BYTES;
pub const DEFAULT_MAX_OPERATIONS: usize = MAX_BROWSER_OPERATIONS;
