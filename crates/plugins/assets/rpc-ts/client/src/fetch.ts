// 浏览器 HTTP / SSE 传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { abortReason, disconnected, invalidResponse, isAbortError, mergeHeaders, single, sseFrames, streamExpected } from './shared'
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
      if (call.signal?.aborted) throw abortReason(call.signal)
      throw isAbortError(error) ? error : disconnected(error)
    }
    if (!response.ok) throw await readErrorResponse(name, response, call.signal)
    return response
  }
  const isStream = (response: Response) => (response.headers.get('content-type') ?? '').startsWith('text/event-stream')
  return {
    async call(name, input, call) {
      const response = await request(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel()
        throw streamExpected(name)
      }
      return readJsonResponse(name, response, call.signal)
    },
    async stream(name, input, call) {
      const response = await request(name, input, call)
      if (!isStream(response)) {
        const value: unknown = await readJsonResponse(name, response, call.signal)
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers.get('x-kxed-kind')
      return { kind: (kind ?? undefined) as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}

async function readResponseText(response: Response, signal: AbortSignal | undefined, status: number): Promise<string> {
  try {
    return await response.text()
  } catch (error) {
    if (signal?.aborted) throw abortReason(signal)
    if (isAbortError(error)) throw error
    throw disconnected(error, status)
  }
}

async function readJsonResponse(name: string, response: Response, signal?: AbortSignal): Promise<unknown> {
  const text = await readResponseText(response, signal, 0)
  if (text.trim().length === 0 && (response.status === 204 || response.status === 205)) return null
  try {
    return JSON.parse(text) as unknown
  } catch (error) {
    throw invalidResponse(name, error)
  }
}

async function readErrorResponse(name: string, response: Response, signal?: AbortSignal): Promise<RpcError> {
  const text = await readResponseText(response, signal, response.status)
  if (text.trim().length === 0) return new RpcError(response.status, null)
  let parsed: unknown
  try {
    parsed = JSON.parse(text) as unknown
  } catch (error) {
    throw invalidResponse(name, error, response.status)
  }
  const body = parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as ErrorBody) : null
  return new RpcError(response.status, body)
}
