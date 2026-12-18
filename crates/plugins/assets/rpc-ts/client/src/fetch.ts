// 浏览器 HTTP / SSE 传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { disconnected, mergeHeaders, single, sseFrames } from './shared'
import type { CallOptions, ProcedureKind, Transport } from './shared'

export interface FetchOptions {
  token?: () => string | undefined
  headers?: Record<string, string>
  fetch?: typeof fetch
}

/** `POST <baseUrl>/_rpc/{name}`；带 token 时发 Bearer，否则沿用同源 cookie。 */
export function fetchTransport(baseUrl = '', options: FetchOptions = {}): Transport {
  const request = async (name: string, input: unknown, call: CallOptions): Promise<Response> => {
    const headers: Record<string, string> = { 'content-type': 'application/json', ...mergeHeaders(options.headers, call.headers) }
    const token = options.token?.()
    if (token) headers.authorization = `Bearer ${token}`
    const send = options.fetch ?? fetch
    let response: Response
    try {
      const init: RequestInit = { method: 'POST', credentials: 'same-origin', headers, signal: call.signal }
      if (input !== undefined) init.body = JSON.stringify(input)
      // 名字整体编码成一个路径段：含 `/` 或 `..` 的名字不能被浏览器归一化成另一个 procedure 的路径。
      response = await send(`${baseUrl}/_rpc/${encodeURIComponent(name)}`, init)
    } catch (error) {
      throw call.signal?.aborted ? error : disconnected(error)
    }
    if (!response.ok) throw new RpcError(response.status, await readBody(response))
    return response
  }
  const isStream = (response: Response) => (response.headers.get('content-type') ?? '').startsWith('text/event-stream')
  return {
    async call(name, input, call) {
      const response = await request(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel()
        throw new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
      }
      return response.json()
    },
    async stream(name, input, call) {
      const response = await request(name, input, call)
      if (!isStream(response)) {
        const value: unknown = await response.json()
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers.get('x-kxed-kind')
      return { kind: (kind ?? undefined) as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}

async function readBody(response: Response): Promise<ErrorBody | null> {
  try {
    return (await response.json()) as ErrorBody
  } catch {
    return null
  }
}
