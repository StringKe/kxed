import type { WireMessage } from '../protocol'

export class LivecellHttpError extends Error {
  constructor(
    readonly status: number,
    readonly retryAfter = false,
    readonly code = '',
  ) {
    super('Livecell HTTP ' + status)
    this.name = 'LivecellHttpError'
  }
}

// 2xx 却不是 JSON（登录网关页、代理错误页）是确定性失败，重放只会拿到同一页。
export class LivecellResponseFormatError extends Error {
  constructor(
    readonly status: number,
    readonly contentType: string,
  ) {
    super(`Livecell HTTP ${status} response is not JSON (${contentType || 'no content-type'})`)
    this.name = 'LivecellResponseFormatError'
  }
}

export class HttpChannel {
  constructor(private readonly endpoint: () => string) {}

  get(signal?: AbortSignal) {
    return this.request({ method: 'GET', credentials: 'same-origin', signal })
  }

  async send(method: 'POST' | 'QUERY', message: WireMessage, signal?: AbortSignal) {
    return this.request({ method, credentials: 'same-origin', headers: { 'content-type': 'application/json', 'x-csrf-token': message.csrf }, body: JSON.stringify(message), signal })
  }

  private async request(init: RequestInit) {
    const response = await fetch(this.endpoint(), init)
    if (!response.ok) throw new LivecellHttpError(response.status, response.headers.has('retry-after'), await errorCode(response))
    try {
      return (await response.json()) as unknown
    } catch (error) {
      // 只改写解析失败；读 body 时的 abort 与网络中断仍按原错误交给重放与超时路径。
      if (error instanceof SyntaxError) throw new LivecellResponseFormatError(response.status, response.headers.get('content-type') || '')
      throw error
    }
  }
}

// 同一个状态码有多种成因（404 既是 page 已回收也是通知不存在），恢复动作只认服务端给的稳定 code。
async function errorCode(response: Response) {
  try {
    const body = (await response.json()) as { code?: unknown } | null
    return typeof body?.code === 'string' ? body.code : ''
  } catch {
    return ''
  }
}
