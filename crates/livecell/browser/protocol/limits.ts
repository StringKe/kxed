export const MAX_RESPONSE_BYTES = 16 * 1024 * 1024
export const MAX_HTML_BYTES = 8 * 1024 * 1024
export const MAX_RESPONSE_CHUNKS = 512
export const MAX_JSON_DEPTH = 32
export const MAX_JSON_NODES = 65_536
export const MAX_JSON_OBJECT_PROPERTIES = 256
export const MAX_JSON_ARRAY_ITEMS = 4_096
export const MAX_JSON_STRING_BYTES = 1024 * 1024
export const MAX_RETURN_VALUES = 128
export const MAX_ASSETS = 128
export const MAX_EFFECTS = 256
export const MAX_DISPATCHES = 256
export const MAX_DISPATCH_PARAMS = 128
export const MAX_WIRE_FIELD_BYTES = 256
// 与服务端 `CommandError` 的字段错误上限同界。
export const MAX_ERROR_FIELDS = 64
export const MAX_ERROR_FIELD_MESSAGES = 8
export const MAX_EFFECT_KIND_BYTES = 64
// 与服务端 `StreamAt::limit` 的 u32 同界。
export const MAX_STREAM_LIMIT = 4_294_967_295
export const MAX_URL_BYTES = 16 * 1024
export const MAX_ASSET_KEY_BYTES = 1024
export const MAX_FIELD_PATH_SEGMENTS = 32
export const MAX_FIELD_INDEX = 4_095
export const MAX_FIELD_PATH_GROWTH = 4_096
export const DEFAULT_RESTORE_OPERATIONS = 128
export const MAX_RESTORE_REQUEST_BYTES = 48 * 1024
