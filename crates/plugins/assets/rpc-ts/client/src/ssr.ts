// Web SSR 传输实现：服务端对接 `__kxed_ssr_call`，客户端水合期消费 `__KXED_DATA__.calls`。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { cancelledError, canonicalJson, headerOf, mergeHeaders, notifyUpgrade, parseApiVersion, single } from './shared'
import type { CallOptions, FrameStream, Transport } from './shared'

export type SsrCallFn = (name: string, inputJson: string, metaJson: string) => Promise<string> | string

export interface SsrTransportOptions {
  /** 默认取全局 `__kxed_ssr_call(name, inputJson, metaJson)`。 */
  call?: SsrCallFn
  /** 脱水调用缓存表（默认优先读取 `globalThis.__KXED_DATA__?.calls`）；键格式为 `${name}:${canonicalJson(input)}`。 */
  dehydrated?: Record<string, unknown>
  /** 客户端水合命中缓存后是否消费即删（默认 true：首屏数据只用一次，之后同名同参调用走 fallback 取最新值；设为 false 时整页生命周期内重复命中）。 */
  consumeOnce?: boolean
  /** 客户端未命中脱水缓存且无 `__kxed_ssr_call` 时的兜底传输（例如 `fetchTransport()`）。 */
  fallback?: Transport
  headers?: Record<string, string>
  apiVersion?: number
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

export function ssrCacheKey(name: string, input: unknown): string {
  return `${name}:${canonicalJson(input ?? null)}`
}

/** Web SSR 传输：服务端对接 `__kxed_ssr_call` 并写入脱水缓存；客户端水合期优先命中 `__KXED_DATA__.calls`，缺失时走 fallback。 */
export function ssrTransport(options: SsrTransportOptions = {}): Transport {
  const resolveCache = (): Record<string, unknown> | undefined => options.dehydrated ?? (globalThis as { __KXED_DATA__?: { calls?: Record<string, unknown> } }).__KXED_DATA__?.calls
  const callSsr = async (name: string, input: unknown, call: CallOptions): Promise<unknown> => {
    const ssrCall = options.call ?? (globalThis as { __kxed_ssr_call?: SsrCallFn }).__kxed_ssr_call
    const cache = resolveCache()
    const key = ssrCacheKey(name, input)
    if (!ssrCall) {
      if (cache && Object.prototype.hasOwnProperty.call(cache, key)) {
        const cached = cache[key]
        if (options.consumeOnce ?? true) delete cache[key]
        return cached
      }
      if (options.fallback) {
        try {
          return await options.fallback.call(name, input, call)
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        }
      }
      throw new RpcError(500, { error: 'ssr_unavailable', code: 'ssr_unavailable', message: 'ssrTransport requires __kxed_ssr_call, dehydrated cache hit, or fallback transport' })
    }
    if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
    const headers = mergeHeaders(options.headers, call.headers)
    const meta = {
      idempotencyKey: headerOf(headers, 'idempotency-key') ?? undefined,
      confirmation: headerOf(headers, 'x-password-confirmation') ?? undefined,
      apiVersion: parseApiVersion(headers, options.apiVersion) ?? undefined,
      headers,
    }
    let raw: unknown
    try {
      raw = await ssrCall(name, canonicalJson(input ?? null), JSON.stringify(meta))
    } catch (err) {
      return notifyUpgrade(options.onUpgradeRequired, err)
    }
    const parsed: unknown = typeof raw === 'string' && raw.length > 0 ? JSON.parse(raw) : raw
    if (typeof parsed === 'object' && parsed !== null && '__kxed_error' in parsed) {
      return notifyUpgrade(options.onUpgradeRequired, (parsed as { __kxed_error: ErrorBody }).__kxed_error)
    }
    if (cache) cache[key] = parsed
    return parsed
  }

  return {
    call: (name, input, call) => callSsr(name, input, call),
    async stream(name, input, call): Promise<FrameStream> {
      const ssrCall = options.call ?? (globalThis as { __kxed_ssr_call?: SsrCallFn }).__kxed_ssr_call
      if (!ssrCall && options.fallback) {
        try {
          return await options.fallback.stream(name, input, call)
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        }
      }
      const value = await callSsr(name, input, call)
      return { single: { value }, frames: single(value) }
    },
  }
}
