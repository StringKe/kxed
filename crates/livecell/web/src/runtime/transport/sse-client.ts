import { SseParser } from './sse-parser'
import { computeBackoffDelay, parseRetryAfterMs, resolveHeaders, type ClientState, type HeaderMap, type HeadersProvider, type PushStreamClient, type RetryPolicy, type SseEvent, type Unsubscribe } from './client-types'

export class SseHttpError extends Error {
  readonly status: number
  readonly retryAfterMs: number

  constructor(status: number, retryAfterMs = 0) {
    super(`SSE HTTP ${status}`)
    this.status = status
    this.retryAfterMs = retryAfterMs
    this.name = 'SseHttpError'
  }
}

export interface SseClientOptions {
  url: string
  headers?: HeadersProvider
  credentials?: RequestCredentials
  lastEventId?: string
  retry?: RetryPolicy
  fatalStatuses?: number[]
  minStableMs?: number
  // 连接建立与每次读到数据之间允许的最长静默；休眠唤醒或代理不发关闭通知就断开时，read() 永不返回，只能靠它重连。
  idleTimeoutMs?: number
  isHealthyEvent?: (event: SseEvent) => boolean
  now?: () => number
  fetch?: typeof globalThis.fetch
  setTimeout?: typeof globalThis.setTimeout
  clearTimeout?: typeof globalThis.clearTimeout
}

export class SseClient implements PushStreamClient<SseEvent> {
  readonly #options: SseClientOptions
  #currentState: ClientState = 'idle'
  readonly #stateListeners = new Set<(state: ClientState) => void>()
  readonly #messageListeners = new Set<(event: SseEvent) => void>()
  readonly #errorListeners = new Set<(error: unknown) => void>()
  readonly #fatalStatuses: Set<number>
  readonly #minStableMs: number
  readonly #isHealthyEvent: (event: SseEvent) => boolean
  readonly #now: () => number
  readonly #fetchImpl: typeof globalThis.fetch
  readonly #setTimer: typeof globalThis.setTimeout
  readonly #clearTimer: typeof globalThis.clearTimeout
  #headerOverrides: HeaderMap = {}
  #lastEventId: string
  #serverRetryMs: number | undefined
  #controller: AbortController | null = null
  #reconnectTimer: ReturnType<typeof globalThis.setTimeout> | null = null
  #attempt = 0
  #generation = 0
  readonly protocol = 'sse'
  readonly url: string

  constructor(options: SseClientOptions) {
    this.#options = options
    this.url = options.url
    this.#lastEventId = options.lastEventId ?? ''
    this.#fatalStatuses = new Set(options.fatalStatuses ?? [401, 403])
    this.#minStableMs = options.minStableMs ?? 1_000
    this.#isHealthyEvent = options.isHealthyEvent ?? (() => true)
    this.#now = options.now ?? (() => Date.now())
    this.#fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init))
    this.#setTimer = options.setTimeout ?? globalThis.setTimeout.bind(globalThis)
    this.#clearTimer = options.clearTimeout ?? globalThis.clearTimeout.bind(globalThis)
  }

  async #openStream(gen: number): Promise<void> {
    if (gen !== this.#generation) return
    this.#setState(this.#attempt === 0 ? 'connecting' : 'reconnecting')
    const controller = new AbortController()
    this.#controller = controller
    let reader: ReadableStreamDefaultReader<Uint8Array> | null = null
    let idled = false
    let idleTimer: ReturnType<typeof globalThis.setTimeout> | null = null
    const armIdle = () => {
      const idleMs = this.#options.idleTimeoutMs
      if (!idleMs) return
      if (idleTimer !== null) this.#clearTimer(idleTimer)
      idleTimer = this.#setTimer(() => {
        idled = true
        controller.abort(new DOMException('SSE stream idle', 'AbortError'))
      }, idleMs)
    }

    try {
      armIdle()
      const baseHeaders = await resolveHeaders(this.#options.headers)
      if (gen !== this.#generation) return
      const headers: HeaderMap = { accept: 'text/event-stream', 'cache-control': 'no-cache', ...baseHeaders, ...this.#headerOverrides }
      if (this.#lastEventId) headers['last-event-id'] = this.#lastEventId

      const response = await this.#fetchImpl(this.url, {
        method: 'GET',
        credentials: this.#options.credentials ?? 'same-origin',
        headers,
        signal: controller.signal,
      })
      if (gen !== this.#generation) return
      if (!response.ok) {
        const retryAfter = parseRetryAfterMs(response.headers?.get('retry-after') ?? null)
        throw new SseHttpError(response.status, retryAfter)
      }

      const openedAt = this.#now()
      let receivedHealthy = false
      this.#setState('open')
      if (!response.body) {
        this.#scheduleReconnect(gen, new Error('SSE response body is empty'))
        return
      }

      const markHealthy = () => {
        receivedHealthy = true
        if (this.#now() - openedAt >= this.#minStableMs) this.#attempt = 0
      }

      const parser = new SseParser({
        onEvent: (event) => {
          if (gen !== this.#generation) return
          if (event.id !== undefined) this.#lastEventId = event.id
          if (this.#isHealthyEvent(event)) markHealthy()
          for (const listener of this.#messageListeners) listener(event)
        },
        onComment: () => {
          if (gen !== this.#generation) return
          markHealthy()
        },
        onRetry: (ms) => {
          this.#serverRetryMs = ms
        },
      })
      if (this.#lastEventId) parser.setLastEventId(this.#lastEventId)

      reader = response.body.getReader()
      while (gen === this.#generation) {
        const { done, value } = await reader.read()
        if (done) break
        armIdle()
        if (value && value.byteLength > 0) parser.feed(value)
      }
      if (gen !== this.#generation || this.state() === 'closed') return
      parser.flush()
      if (gen !== this.#generation || this.state() === 'closed') return
      if (receivedHealthy && this.#now() - openedAt >= this.#minStableMs) this.#attempt = 0
      this.#scheduleReconnect(gen, new Error('SSE stream ended'))
    } catch (error) {
      if (gen !== this.#generation) return
      if (idled) return this.#scheduleReconnect(gen, new Error('SSE stream idle'))
      if (controller.signal.aborted) return
      this.#emitError(error)
      if (error instanceof SseHttpError && this.#fatalStatuses.has(error.status)) {
        this.#setState('closed')
        return
      }
      this.#scheduleReconnect(gen, error)
    } finally {
      if (idleTimer !== null) this.#clearTimer(idleTimer)
      if (this.#controller === controller) this.#controller = null
      if (reader) {
        try {
          await reader.cancel()
        } catch {
          // 忽略已取消流的异常
        }
      }
    }
  }

  #scheduleReconnect(gen: number, error: unknown): void {
    if (gen !== this.#generation || this.#currentState === 'closed') return
    const policy = this.#options.retry
    const maxAttempts = policy?.maxAttempts ?? Number.POSITIVE_INFINITY
    if (this.#attempt >= maxAttempts || (policy?.shouldRetry && !policy.shouldRetry(error, this.#attempt))) {
      this.#setState('closed')
      return
    }
    const retryAfter = error instanceof SseHttpError ? error.retryAfterMs : 0
    const effectivePolicy: RetryPolicy = {
      ...policy,
      baseDelayMs: this.#serverRetryMs ?? policy?.baseDelayMs ?? 250,
    }
    const delay = computeBackoffDelay(this.#attempt, effectivePolicy, retryAfter)
    this.#attempt += 1
    this.#setState('reconnecting')
    this.#reconnectTimer = this.#setTimer(() => {
      this.#reconnectTimer = null
      if (gen === this.#generation) void this.#openStream(gen)
    }, delay)
  }

  #abortCurrent(): void {
    const controller = this.#controller
    this.#controller = null
    controller?.abort(new DOMException('SSE stream aborted', 'AbortError'))
  }

  #clearReconnectTimer(): void {
    if (this.#reconnectTimer !== null) {
      this.#clearTimer(this.#reconnectTimer)
      this.#reconnectTimer = null
    }
  }

  #setState(next: ClientState): void {
    if (this.#currentState === next) return
    this.#currentState = next
    for (const listener of this.#stateListeners) listener(next)
  }

  #emitError(error: unknown): void {
    for (const listener of this.#errorListeners) listener(error)
  }

  state(): ClientState {
    return this.#currentState
  }

  getLastEventId(): string {
    return this.#lastEventId
  }

  onState(listener: (state: ClientState) => void): Unsubscribe {
    this.#stateListeners.add(listener)
    return () => {
      this.#stateListeners.delete(listener)
    }
  }

  onMessage(listener: (event: SseEvent) => void): Unsubscribe {
    this.#messageListeners.add(listener)
    return () => {
      this.#messageListeners.delete(listener)
    }
  }

  onEvent(eventName: string, listener: (event: SseEvent) => void): Unsubscribe {
    return this.onMessage((event) => {
      if (event.event === eventName) listener(event)
    })
  }

  onError(listener: (error: unknown) => void): Unsubscribe {
    this.#errorListeners.add(listener)
    return () => {
      this.#errorListeners.delete(listener)
    }
  }

  connect(): void {
    if (this.#currentState === 'connecting' || this.#currentState === 'open') return
    this.#clearReconnectTimer()
    this.#attempt = 0
    this.#generation += 1
    void this.#openStream(this.#generation)
  }

  rebind(headers: HeaderMap): void {
    this.#headerOverrides = { ...this.#headerOverrides, ...headers }
    if (this.#currentState === 'idle' || this.#currentState === 'closed') return
    this.#clearReconnectTimer()
    this.#abortCurrent()
    this.#attempt = 0
    this.#generation += 1
    void this.#openStream(this.#generation)
  }

  close(): void {
    if (this.#currentState === 'closed') return
    this.#generation += 1
    this.#clearReconnectTimer()
    this.#abortCurrent()
    this.#setState('closed')
  }
}

export function createSseClient(options: SseClientOptions): SseClient {
  return new SseClient(options)
}
