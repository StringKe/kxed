// NSH QuickJS 传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { assertOnline, cancelledError, disconnected, mergeHeaders, notifyUpgrade, single, sseFrames } from './shared'
import type { CallOptions, FrameStream, ProcedureKind, Transport } from './shared'

export interface NshTransportOptions {
  baseUrl?: string
  endpoint?: string
  token?: () => string | undefined
  headers?: Record<string, string> | (() => Record<string, string> | Promise<Record<string, string>>)
  fetch?: typeof fetch
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

/** 适配 NSH QuickJS（原生 `fetch` + `res.text()` 兼容，无浏览器 Cookie 依赖，支持 Bearer 凭据与 426 升级回调）。 */
export function nshTransport(baseUrlOrOptions: string | NshTransportOptions = '', maybeOptions: NshTransportOptions = {}): Transport {
  const opts = typeof baseUrlOrOptions === 'string' ? { ...maybeOptions, baseUrl: baseUrlOrOptions } : baseUrlOrOptions
  const base = (opts.baseUrl ?? '').replace(/\/+$/, '')
  const endpoint = (opts.endpoint ?? '/_rpc').replace(/\/+$/, '')

  const sendRequest = async (name: string, input: unknown, call: CallOptions): Promise<Response> => {
    if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
    if (opts.isOnline) await assertOnline(opts.isOnline)
    const extra = typeof opts.headers === 'function' ? await opts.headers() : opts.headers
    const headers: Record<string, string> = { 'content-type': 'application/json', ...mergeHeaders(extra, call.headers) }
    const token = opts.token?.()
    if (token) headers.authorization = `Bearer ${token}`
    const send = opts.fetch ?? fetch
    let response: Response
    try {
      const init: RequestInit = { method: 'POST', headers, signal: call.signal }
      if (input !== undefined) init.body = JSON.stringify(input)
      // 名字整体编码成一个路径段，含 `/` 或 `..` 的名字不能落到另一个 procedure 的路径上。
      response = await send(`${base}${endpoint}/${encodeURIComponent(name)}`, init)
    } catch (error) {
      throw call.signal?.aborted ? error : disconnected(error)
    }
    if (!response.ok) {
      const errBody = await readNshBody(response)
      return notifyUpgrade(opts.onUpgradeRequired, new RpcError(response.status, errBody))
    }
    return response
  }

  const readNshJson = async (response: Response): Promise<unknown> => {
    if (typeof response.text === 'function') {
      const text = await response.text()
      return text.length > 0 ? (JSON.parse(text) as unknown) : null
    }
    return response.json()
  }

  const readNshBody = async (response: Response): Promise<ErrorBody | null> => {
    try {
      return (await readNshJson(response)) as ErrorBody
    } catch {
      return null
    }
  }

  const isStream = (response: Response) => (response.headers?.get?.('content-type') ?? '').startsWith('text/event-stream')

  return {
    async call(name, input, call) {
      const response = await sendRequest(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel?.()
        throw new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
      }
      return readNshJson(response)
    },
    async stream(name, input, call): Promise<FrameStream> {
      const response = await sendRequest(name, input, call)
      if (!isStream(response)) {
        const value = await readNshJson(response)
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers?.get?.('x-kxed-kind') ?? undefined
      return { kind: kind as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}
