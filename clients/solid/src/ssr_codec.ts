import { configure } from 'safe-stable-stringify'
import { RpcError, type ErrorBody, type Transport } from './types.js'

const stableStringify = configure({ deterministic: true })

export interface RpcCacheScope {
  tenant?: string
  viewerId?: string
  buildId?: string
}

export type SsrHostCallFn = (name: string, inputJson: string, metaJson: string) => Promise<string>

const DEHYDRATED_ESCAPE_RE = /[<>&\u2028\u2029]/g
const DEHYDRATED_ESCAPE_MAP: Record<string, string> = {
  '<': '\\u003c',
  '>': '\\u003e',
  '&': '\\u0026',
  '\u2028': '\\u2028',
  '\u2029': '\\u2029',
}

/** 转义脱水 JSON 中的危险字符（< > & \u2028 \u2029），单遍正则替换防止 <script> 闭合与 XSS 注入。 */
export function escapeDehydratedJson(value: unknown): string {
  const json = JSON.stringify(value) ?? 'null'
  return json.replace(DEHYDRATED_ESCAPE_RE, (ch) => DEHYDRATED_ESCAPE_MAP[ch]!)
}

/** 规范化 JSON 序列化：基本类型零分配快路径，对象经 safe-stable-stringify 确定性排序输出。 */
export function canonicalJson(value: unknown): string {
  if (value === undefined || value === null) return 'null'
  const kind = typeof value
  if (kind === 'boolean') return value ? 'true' : 'false'
  if (kind === 'number') return Number.isFinite(value) ? String(value) : 'null'
  if (kind === 'string') return JSON.stringify(value)
  return stableStringify(value) ?? 'null'
}

/** 生成与 `WebSsrPlugin` `__kxed_ssr_call` 一致的调用键 (`name + ":" + canonicalInputJson`)。 */
export function buildSsrCallKey(name: string, input?: unknown): string {
  return `${name}:${canonicalJson(input)}`
}

/** 按 (tenant, viewer_id, build_id, name, canonicalInput) 生成隔离缓存键，杜绝跨租户/跨用户/跨版本串号。 */
export function buildRpcCacheKey(params: {
  name: string
  input?: unknown
  serializedInput?: string
  tenant?: string
  viewerId?: string
  buildId?: string
}): string {
  const tenant = params.tenant ?? ''
  const viewerId = params.viewerId ?? ''
  const buildId = params.buildId ?? ''
  const serialized = params.serializedInput ?? canonicalJson(params.input)
  return `${tenant}\u0000${viewerId}\u0000${buildId}\u0000${params.name}\u0000${serialized}`
}

export function scopeMatches(expected: RpcCacheScope, actual: RpcCacheScope): boolean {
  return (
    (expected.tenant ?? '') === (actual.tenant ?? '') &&
    (expected.viewerId ?? '') === (actual.viewerId ?? '') &&
    (expected.buildId ?? '') === (actual.buildId ?? '')
  )
}

function serializeSsrMeta(headers?: Record<string, string>): string {
  if (!headers) return ''
  let hasAny = false
  let idempotencyKey: string | undefined
  let confirmation: string | undefined
  let apiVersion: number | undefined
  for (const key in headers) {
    if (!Object.prototype.hasOwnProperty.call(headers, key)) continue
    hasAny = true
    const lower = key.toLowerCase()
    const val = headers[key]
    if (lower === 'idempotency-key' && val) idempotencyKey = val
    else if (lower === 'x-password-confirmation' && val) confirmation = val
    else if (lower === 'x-api-version' && val) {
      const parsed = Number.parseInt(val, 10)
      if (Number.isFinite(parsed) && parsed > 0) apiVersion = parsed
    }
  }
  if (!hasAny) return ''
  return JSON.stringify({
    ...(idempotencyKey !== undefined ? { idempotencyKey } : {}),
    ...(confirmation !== undefined ? { confirmation } : {}),
    ...(apiVersion !== undefined ? { apiVersion } : {}),
    headers,
  })
}

function parseSsrHostError(error: unknown): unknown {
  if (error instanceof RpcError) return error
  const raw = typeof error === 'string' ? error : error instanceof Error ? error.message : null
  if (!raw || raw[0] !== '{') return error
  try {
    const parsed: unknown = JSON.parse(raw)
    if (parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed)) {
      const body = parsed as ErrorBody
      if (typeof body.status === 'number' || typeof body.error === 'string' || typeof body.code === 'string') {
        return new RpcError(body.status ?? 500, body)
      }
    }
  } catch {
    // 非 JSON 错误文本保留原错误对象
  }
  return error
}

/** 面向 `WebSsrPlugin` `__kxed_ssr_call` 的零重复序列化传输层：复用 `serializedInput`，空输入/空头传空串。 */
export function createSsrHostTransport(callFn?: SsrHostCallFn): Transport {
  const resolveCall = (): SsrHostCallFn | undefined =>
    callFn ?? (globalThis as { __kxed_ssr_call?: SsrHostCallFn }).__kxed_ssr_call

  return {
    async call(name, input, options) {
      const invoke = resolveCall()
      if (!invoke) {
        throw new RpcError(500, {
          error: 'ssr_unavailable',
          code: 'ssr_unavailable',
          message: 'createSsrHostTransport requires callFn or globalThis.__kxed_ssr_call',
        })
      }
      const inputJson = input === undefined ? '' : (options.serializedInput ?? canonicalJson(input))
      const metaJson = serializeSsrMeta(options.headers)
      let raw: string
      try {
        raw = await invoke(name, inputJson, metaJson)
      } catch (err) {
        throw parseSsrHostError(err)
      }
      return raw.length > 0 ? (JSON.parse(raw) as unknown) : undefined
    },
    async stream() {
      throw new RpcError(400, {
        error: 'rpc_stream_unsupported',
        code: 'rpc_stream_unsupported',
        message: 'streaming procedures are not supported during SSR',
      })
    },
  }
}
