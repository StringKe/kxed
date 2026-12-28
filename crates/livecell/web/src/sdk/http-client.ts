import { SseParser } from '#runtime/transport/sse-parser'
import { parseRetryAfterMs, resolveHeaders, type ClientState, type CommandRequestOptions, type CommandTransportClient, type HeaderMap, type HeadersProvider, type SseEvent, type Unsubscribe } from '#runtime/transport/client-types'

export class HttpClientError extends Error {
  readonly status: number
  readonly code: string
  readonly retryAfterMs: number
  readonly requestId: string
  readonly body: unknown

  constructor(status: number, code = '', retryAfterMs = 0, requestId = '', body: unknown = null) {
    super(`HTTP ${status}${code ? ` (${code})` : ''}`)
    this.status = status
    this.code = code
    this.retryAfterMs = retryAfterMs
    this.requestId = requestId
    this.body = body
    this.name = 'HttpClientError'
  }
}

export interface HttpClientOptions {
  url?: string
  headers?: HeadersProvider
  csrfToken?: string | (() => string | undefined)
  csrfHeader?: string
  credentials?: RequestCredentials
  timeoutMs?: number
  fetch?: typeof globalThis.fetch
  setTimeout?: typeof globalThis.setTimeout
  clearTimeout?: typeof globalThis.clearTimeout
}

export interface HttpRequestOptions extends CommandRequestOptions {
  body?: unknown
}

export interface HttpStreamHandlers {
  onEvent?: (event: SseEvent) => void
  onChunk?: (chunk: string) => void
  onError?: (error: unknown) => void
  onClose?: (info: { aborted: boolean }) => void
}

export interface HttpStreamOptions extends CommandRequestOptions {
  method?: string
}

export interface HttpStreamHandle {
  readonly done: Promise<void>
  abort(reason?: unknown): void
}

export class HttpClient implements CommandTransportClient {
  readonly #options: HttpClientOptions
  #currentState: ClientState = 'open'
  readonly #stateListeners = new Set<(state: ClientState) => void>()
  readonly #activeControllers = new Set<AbortController>()
  readonly #fetchImpl: typeof globalThis.fetch
  readonly #setTimer: typeof globalThis.setTimeout
  readonly #clearTimer: typeof globalThis.clearTimeout
  readonly #csrfHeader: string
  readonly protocol = 'http'
  readonly url: string

  constructor(options: HttpClientOptions = {}) {
    this.#options = options
    this.url = options.url ?? ''
    this.#csrfHeader = options.csrfHeader ?? 'x-csrf-token'
    this.#fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init))
    this.#setTimer = options.setTimeout ?? globalThis.setTimeout.bind(globalThis)
    this.#clearTimer = options.clearTimeout ?? globalThis.clearTimeout.bind(globalThis)
  }

  async #runStream(urlOrPath: string, body: unknown, handlers: HttpStreamHandlers, options: HttpStreamOptions, controller: AbortController, cleanup: () => void): Promise<void> {
    let aborted = false
    let reader: ReadableStreamDefaultReader<Uint8Array> | null = null
    try {
      this.#assertOpen()
      const url = this.#resolveUrl(urlOrPath)
      const headers = await this.#buildHeaders({ accept: 'text/event-stream', ...options.headers }, body !== undefined, url)
      const response = await this.#fetchImpl(url, {
        method: options.method ?? 'POST',
        credentials: options.credentials ?? this.#options.credentials ?? 'same-origin',
        headers,
        body: serializeBody(body),
        signal: controller.signal,
      })
      if (!response.ok) throw await toHttpError(response)
      if (!response.body) return

      const parser = new SseParser({ onEvent: (event) => handlers.onEvent?.(event) })
      const chunkDecoder = new TextDecoder('utf-8')
      reader = response.body.getReader()
      while (true) {
        const { done, value } = await reader.read()
        if (done) break
        if (value && value.byteLength > 0) {
          const text = chunkDecoder.decode(value, { stream: true })
          if (text) handlers.onChunk?.(text)
          parser.feed(value)
        }
      }
      const tail = chunkDecoder.decode()
      if (tail) handlers.onChunk?.(tail)
      parser.flush()
    } catch (error) {
      if (controller.signal.aborted || isAbortError(error)) {
        aborted = true
      } else if (handlers.onError) {
        handlers.onError(error)
      } else {
        throw error
      }
    } finally {
      if (reader) {
        try {
          await reader.cancel()
        } catch {
          // 忽略流已结束或已取消时的 cancel 异常
        }
      }
      cleanup()
      handlers.onClose?.({ aborted })
    }
  }

  #assertOpen(): void {
    if (this.#currentState === 'closed') throw new DOMException('HttpClient is closed', 'AbortError')
  }

  #resolveUrl(urlOrPath: string): string {
    if (!urlOrPath) return this.url
    if (/^[a-zA-Z][a-zA-Z\d+\-.]*:/.test(urlOrPath) || urlOrPath.startsWith('/') || !this.url) return urlOrPath
    return `${this.url.replace(/\/+$/, '')}/${urlOrPath.replace(/^\/+/, '')}`
  }

  async #buildHeaders(extra: HeaderMap | undefined, hasBody: boolean, url: string): Promise<HeaderMap> {
    const base = await resolveHeaders(this.#options.headers)
    const merged: HeaderMap = { ...base, ...extra }
    const csrf = typeof this.#options.csrfToken === 'function' ? this.#options.csrfToken() : this.#options.csrfToken
    // CSRF 令牌只发给本站；绝对地址指向第三方时不能带出去。没有 location 的非浏览器环境里没有「本站」可比，照常附加。
    const sameOrigin = typeof location === 'undefined' || new URL(url, location.href).origin === location.origin
    if (csrf && sameOrigin && !hasHeader(merged, this.#csrfHeader)) merged[this.#csrfHeader] = csrf
    if (hasBody && !hasHeader(merged, 'content-type')) merged['content-type'] = 'application/json'
    return merged
  }

  #createController(externalSignal?: AbortSignal, timeoutMs?: number) {
    const controller = new AbortController()
    this.#activeControllers.add(controller)
    let timer: ReturnType<typeof globalThis.setTimeout> | null = null

    const listening = new AbortController()
    if (externalSignal) {
      const onExternalAbort = () => controller.abort(externalSignal.reason ?? new DOMException('Aborted', 'AbortError'))
      if (externalSignal.aborted) onExternalAbort()
      else externalSignal.addEventListener('abort', onExternalAbort, { once: true, signal: listening.signal })
    }
    if (timeoutMs && timeoutMs > 0) {
      timer = this.#setTimer(() => controller.abort(new DOMException(`Request timed out after ${timeoutMs}ms`, 'TimeoutError')), timeoutMs)
    }

    return {
      controller,
      cleanup: () => {
        this.#activeControllers.delete(controller)
        if (timer !== null) this.#clearTimer(timer)
        listening.abort()
      },
    }
  }

  state(): ClientState {
    return this.#currentState
  }

  onState(listener: (state: ClientState) => void): Unsubscribe {
    this.#stateListeners.add(listener)
    return () => {
      this.#stateListeners.delete(listener)
    }
  }

  close(reason?: unknown): void {
    if (this.#currentState === 'closed') return
    this.#currentState = 'closed'
    for (const controller of this.#activeControllers) controller.abort(reason ?? new DOMException('HttpClient closed', 'AbortError'))
    this.#activeControllers.clear()
    for (const listener of this.#stateListeners) listener('closed')
  }

  async request<TRes = unknown>(urlOrPath: string, init: HttpRequestOptions = {}): Promise<TRes> {
    this.#assertOpen()
    const { controller, cleanup } = this.#createController(init.signal, init.timeoutMs ?? this.#options.timeoutMs)
    try {
      const url = this.#resolveUrl(urlOrPath)
      const headers = await this.#buildHeaders(init.headers, init.body !== undefined, url)
      const body = serializeBody(init.body)
      const response = await this.#fetchImpl(url, {
        method: init.method ?? 'GET',
        credentials: init.credentials ?? this.#options.credentials ?? 'same-origin',
        headers,
        body,
        signal: controller.signal,
      })
      if (!response.ok) throw await toHttpError(response)
      if (response.status === 204) return undefined as TRes
      const contentType = response.headers?.get('content-type') ?? ''
      if (contentType.toLowerCase().includes('json')) return (await response.json()) as TRes
      if (typeof response.text === 'function' && contentType && !contentType.toLowerCase().includes('json')) return (await response.text()) as TRes
      if (typeof response.json === 'function') return (await response.json()) as TRes
      return (await response.text()) as TRes
    } finally {
      cleanup()
    }
  }

  post<TReq = unknown, TRes = unknown>(urlOrPath: string, body?: TReq, options: CommandRequestOptions = {}): Promise<TRes> {
    return this.request<TRes>(urlOrPath, { ...options, method: 'POST', body })
  }

  query<TReq = unknown, TRes = unknown>(urlOrPath: string, body?: TReq, options: CommandRequestOptions = {}): Promise<TRes> {
    return this.request<TRes>(urlOrPath, { ...options, method: 'QUERY', body })
  }

  send<TReq = unknown, TRes = unknown>(payload: TReq, options: CommandRequestOptions = {}): Promise<TRes> {
    return this.request<TRes>(this.url, { ...options, method: options.method ?? 'POST', body: payload })
  }

  stream(urlOrPath: string, body: unknown, handlers: HttpStreamHandlers, options: HttpStreamOptions = {}): HttpStreamHandle {
    const { controller, cleanup } = this.#createController(options.signal, options.timeoutMs ?? this.#options.timeoutMs)
    const done = this.#runStream(urlOrPath, body, handlers, options, controller, cleanup)
    return {
      done,
      abort: (reason?: unknown) => controller.abort(reason ?? new DOMException('Stream aborted', 'AbortError')),
    }
  }
}

function serializeBody(body: unknown): BodyInit | undefined {
  if (body === undefined) return undefined
  if (typeof body === 'string' || body instanceof Uint8Array || body instanceof ArrayBuffer || (typeof FormData !== 'undefined' && body instanceof FormData) || (typeof Blob !== 'undefined' && body instanceof Blob)) {
    return body as BodyInit
  }
  return JSON.stringify(body)
}

async function toHttpError(response: Response): Promise<HttpClientError> {
  const retryAfter = parseRetryAfterMs(response.headers?.get('retry-after') ?? null)
  const headerReqId = response.headers?.get('x-request-id')?.trim() ?? ''
  let body: unknown = null
  let code = ''
  let bodyReqId = ''
  try {
    body = await response.json()
    if (body && typeof body === 'object') {
      const record = body as Record<string, unknown>
      if (typeof record.error === 'string') code = record.error
      if (typeof record.request_id === 'string') bodyReqId = record.request_id.trim()
    }
  } catch {
    body = null
  }
  return new HttpClientError(response.status, code, retryAfter, headerReqId || bodyReqId, body)
}

function hasHeader(headers: HeaderMap, target: string): boolean {
  const lower = target.toLowerCase()
  return Object.keys(headers).some((key) => key.toLowerCase() === lower)
}

function isAbortError(error: unknown): boolean {
  return Boolean(error && typeof error === 'object' && (error as { name?: string }).name === 'AbortError')
}

export function createHttpClient(options?: HttpClientOptions): HttpClient {
  return new HttpClient(options)
}
