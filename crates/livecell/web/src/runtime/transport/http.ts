import type { WireMessage } from '#runtime/protocol/index'

export class LivecellHttpError extends Error {
  readonly status: number
  readonly retryAfter: boolean
  readonly code: string
  readonly retryAfterMs: number
  readonly requestId: string

  constructor(status: number, retryAfter = false, code = '', retryAfterMs = 0, requestId = '') {
    super('Livecell HTTP ' + status)
    this.status = status
    this.retryAfter = retryAfter
    this.code = code
    this.retryAfterMs = retryAfterMs
    this.requestId = requestId
    this.name = 'LivecellHttpError'
  }
}

// 429 与 503 + Retry-After 是服务端在执行前拒绝的暂时状态：重发安全，也不代表请求本身有缺陷。
export function rejectedBeforeExecution(error: unknown): error is LivecellHttpError {
  return error instanceof LivecellHttpError && (error.status === 429 || (error.status === 503 && error.retryAfter))
}

// 2xx 却不是 JSON（登录网关页、代理错误页）是确定性失败，重放只会拿到同一页。
export class LivecellResponseFormatError extends Error {
  readonly status: number
  readonly contentType: string

  constructor(status: number, contentType: string) {
    super(`Livecell HTTP ${status} response is not JSON (${contentType || 'no content-type'})`)
    this.status = status
    this.contentType = contentType
    this.name = 'LivecellResponseFormatError'
  }
}

export const LIVECELL_CAPS_HEADER = 'x-kxed-livecell-caps'
export const LIVECELL_CAPS_VALUE = 'region-patch'

export class HttpChannel {
  readonly #endpoint: () => string

  constructor(endpoint: () => string) {
    this.#endpoint = endpoint
  }

  async #request(init: RequestInit) {
    const response = await fetch(this.#endpoint(), init)
    const debugTraceId = response.headers?.get('x-kxed-debug-id')?.trim()
    if (debugTraceId && typeof window !== 'undefined') {
      window.dispatchEvent(new CustomEvent('kxed:debug-trace', { detail: { id: debugTraceId, transport: 'http' } }))
    }
    if (!response.ok) {
      const retryAfter = response.headers?.get('retry-after') ?? null
      const headerRequestId = response.headers?.get('x-request-id')?.trim() ?? ''
      const parsed = await errorMeta(response)
      const requestId = headerRequestId || parsed.requestId
      throw new LivecellHttpError(response.status, retryAfter !== null, parsed.code, retryAfterMs(retryAfter), requestId)
    }
    const contentType = response.headers?.get('content-type') ?? ''
    if (contentType && !contentType.toLowerCase().includes('json')) {
      throw new LivecellResponseFormatError(response.status, contentType)
    }
    try {
      return (await response.json()) as unknown
    } catch (error) {
      // 只改写解析失败；读 body 时的 abort 与网络中断仍按原错误交给重放与超时路径。
      if (error instanceof SyntaxError) throw new LivecellResponseFormatError(response.status, contentType)
      throw error
    }
  }

  get(signal?: AbortSignal) {
    return this.#request({ method: 'GET', credentials: 'same-origin', signal })
  }

  async send(method: 'POST' | 'QUERY', message: WireMessage, signal?: AbortSignal) {
    return this.#request({
      method,
      credentials: 'same-origin',
      headers: {
        'content-type': 'application/json',
        'x-csrf-token': message.csrf,
        [LIVECELL_CAPS_HEADER]: LIVECELL_CAPS_VALUE,
      },
      body: JSON.stringify(message),
      signal,
    })
  }
}

// Retry-After 可以是秒数或 HTTP 日期；解析不了按 0，退回客户端自己的退避。
export function retryAfterMs(value: string | null): number {
  if (value === null || value.trim() === '') return 0
  const seconds = Number(value)
  if (Number.isFinite(seconds)) return Math.max(0, seconds * 1000)
  const date = Date.parse(value)
  return Number.isNaN(date) ? 0 : Math.max(0, date - Date.now())
}

// 同一个状态码有多种成因（404 既是 page 已回收也是通知不存在），恢复动作只认服务端给的稳定 code；同时提取响应体回退的 request_id。
async function errorMeta(response: Response): Promise<{ code: string; requestId: string }> {
  try {
    const body = (await response.json()) as { error?: unknown; request_id?: unknown } | null
    return {
      code: typeof body?.error === 'string' ? body.error : '',
      requestId: typeof body?.request_id === 'string' ? body.request_id.trim() : '',
    }
  } catch {
    return { code: '', requestId: '' }
  }
}
