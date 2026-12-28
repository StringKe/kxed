import { ensureBundle } from './bundles'
import type { HeaderMap, SseEvent } from './client-types'
import type { WebTransportClient } from './webtransport-client'
import { SseClient, SseHttpError } from './sse-client'
import type { TransportReceiver } from './types'

export type PushTransportMode = 'none' | 'sse' | 'websocket' | 'webtransport'

export interface PushPageCredentials {
  endpoint: string
  page: string
  connection: string
  csrf: string
  revision: number
  guard: string
  wtUrl: string
}

export interface SsePushLifecycle {
  connected?: () => void
  unauthorized(): void
  // 调用时推送通道已停。宿主有 POST 在途时不得重挂：该 POST 已让服务端 revision 前进，重连带旧 revision 必然冲突，重挂会把已执行的命令判失败并诱使用户重复提交；命令回执应用后推送按新 revision 重开。
  reconcile(): void
  expired?: () => void
  malformed(error: unknown): void
}

const UNAUTHORIZED_EVENT = 'kxed.unauthorized'
const SSE_CONNECT_EVENT_ID = 'sse-connect'
// 服务端每 15 秒写一帧 `: ping` 注释且间隔不可配置：静默超过它的 3 倍就视为连接已死。
const SSE_IDLE_TIMEOUT_MS = 45_000

type Frame = Record<string, unknown>
type FrameAction = 'unauthorized' | 'expired' | 'reconcile'

// 连接确认帧可能带 revision_conflict；常规推送帧里它是命令冲突，仍交给 receive 处理。
const CONNECT_ERROR_ACTIONS = new Map<string, FrameAction>([
  ['unauthorized', 'unauthorized'],
  ['page_gone', 'expired'],
  ['revision_conflict', 'reconcile'],
  ['topic_lagged', 'reconcile'],
])
const PUSH_ERROR_ACTIONS = new Map<string, FrameAction>([
  ['unauthorized', 'unauthorized'],
  ['page_gone', 'expired'],
  ['topic_lagged', 'reconcile'],
])

// 健康判断先于转发，同一个事件对象只解析一次。
const parsedEvents = new WeakMap<SseEvent, { frame: Frame } | { error: unknown }>()

function parseFrame(raw: string): { frame: Frame | null } | { error: unknown } {
  try {
    const parsed = JSON.parse(raw)
    return { frame: parsed && typeof parsed === 'object' ? (parsed as Frame) : null }
  } catch (error) {
    return { error }
  }
}

function frameOfEvent(event: SseEvent): { frame: Frame | null } | { error: unknown } {
  const cached = parsedEvents.get(event)
  if (cached) return cached as { frame: Frame } | { error: unknown }
  const result = parseFrame(event.data)
  if ('frame' in result && result.frame) parsedEvents.set(event, { frame: result.frame })
  else if ('error' in result) parsedEvents.set(event, result)
  return result
}

function hasRemount(frame: Frame): boolean {
  return Array.isArray(frame.effects) && frame.effects.some((effect: any) => effect?.kind === 'remount')
}

function isHealthySseFrame(event: SseEvent): boolean {
  if (event.event === UNAUTHORIZED_EVENT || !event.data) return false
  const result = frameOfEvent(event)
  return 'frame' in result && result.frame !== null && !result.frame.error && !hasRemount(result.frame)
}

function buildHeaders(creds: PushPageCredentials): HeaderMap {
  const headers: HeaderMap = {
    'X-Livecell-Page': creds.page,
    'X-Livecell-Connection': creds.connection,
    'X-Livecell-Csrf': creds.csrf,
    'X-Livecell-Revision': String(creds.revision),
  }
  if (creds.guard) headers['X-Livecell-Guard'] = creds.guard
  return headers
}

export class SsePushTransport {
  readonly #credentials: () => PushPageCredentials
  readonly #receive: TransportReceiver
  readonly #lifecycle: SsePushLifecycle
  #sse: SseClient | null = null
  #wt: WebTransportClient | null = null
  #activeMode: 'none' | 'sse' | 'webtransport' = 'none'
  #streamId = ''
  #generation = 0

  constructor(credentials: () => PushPageCredentials, receive: TransportReceiver, lifecycle: SsePushLifecycle) {
    this.#credentials = credentials
    this.#receive = receive
    this.#lifecycle = lifecycle
  }

  #startSse(endpoint: string, gen: number): void {
    const client = new SseClient({
      url: `${endpoint}/stream`,
      headers: () => buildHeaders(this.#credentials()),
      retry: { baseDelayMs: 500, maxDelayMs: 30_000 },
      idleTimeoutMs: SSE_IDLE_TIMEOUT_MS,
      isHealthyEvent: isHealthySseFrame,
      fetch: async (input, init) => {
        const response = await globalThis.fetch(input, init)
        if (gen === this.#generation && response.ok) {
          this.#streamId = response.headers?.get('x-livecell-stream-id') ?? ''
        }
        return response
      },
    })
    client.onState((state) => {
      if (gen === this.#generation && state === 'open') this.#lifecycle.connected?.()
    })
    client.onMessage((event) => this.#handleSseEvent(event, gen))
    client.onError((error) => {
      if (gen !== this.#generation) return
      if (error instanceof SseHttpError && (error.status === 401 || error.status === 403)) {
        this.stop()
        this.#lifecycle.unauthorized()
        return
      }
      this.#lifecycle.malformed(error)
    })
    this.#sse = client
    this.#activeMode = 'sse'
    client.connect()
  }

  async #startWebTransport(creds: PushPageCredentials, gen: number) {
    if (!window.Kxed?.clients?.WebTransportClient) {
      await ensureBundle('clients').catch(() => {})
      if (gen !== this.#generation) return
    }
    const Wt = window.Kxed?.clients?.WebTransportClient
    if (!Wt?.isSupported()) return this.#startSse(creds.endpoint, gen)
    // 握手失败时 WebTransportClient 自己吞掉错误并重试，connect() 照常返回：回落必须挂在状态上。
    // 只有从未连上过才放弃重试；已连上后的断线仍由客户端重连。
    let opened = false
    const client = new Wt({ url: creds.wtUrl, retry: { shouldRetry: () => opened } })
    const fallback = () => {
      if (gen !== this.#generation) return
      this.stop()
      this.#startSse(creds.endpoint, this.#generation)
    }
    client.onState((state) => {
      if (gen !== this.#generation) return
      if (state === 'open') {
        opened = true
        this.#lifecycle.connected?.()
      } else if (state === 'closed') fallback()
    })
    client.onMessage((message) => {
      if (gen !== this.#generation) return
      if (typeof message === 'string') {
        this.#forwardPayload(message)
        return
      }
      if (message && typeof message === 'object') {
        void this.#receive(message)
      }
    })
    client.onError((error) => {
      if (gen !== this.#generation) return
      this.#lifecycle.malformed(error)
    })
    this.#wt = client
    void client.connect().catch((error) => {
      if (gen !== this.#generation) return
      this.#lifecycle.malformed(error)
      fallback()
    })
  }

  #handleSseEvent(event: SseEvent, gen: number): void {
    if (gen !== this.#generation) return
    if (event.event === UNAUTHORIZED_EVENT) {
      this.stop()
      this.#lifecycle.unauthorized()
      return
    }
    if (!event.data) return
    this.#dispatchResult(frameOfEvent(event))
  }

  #forwardPayload(raw: string): void {
    this.#dispatchResult(parseFrame(raw))
  }

  #dispatchResult(result: { frame: Frame | null } | { error: unknown }): void {
    if ('error' in result) {
      this.#lifecycle.malformed(result.error)
      return
    }
    if (result.frame) this.#dispatchFrame(result.frame)
  }

  #dispatchFrame(record: Frame): void {
    const err = record.error as { code?: string; message?: string } | null | undefined
    if (hasRemount(record)) return this.#act('reconcile')
    const isConnect = record.event_id === SSE_CONNECT_EVENT_ID
    const action = err?.code ? (isConnect ? CONNECT_ERROR_ACTIONS : PUSH_ERROR_ACTIONS).get(err.code) : undefined
    if (action) return this.#act(action)
    if (isConnect) {
      if (err) {
        this.#lifecycle.malformed(new Error(err.message || `Livecell SSE connect error: ${err.code || 'unknown'}`))
        return
      }
      delete record.event_id
    }
    void this.#receive(record)
  }

  #act(action: FrameAction): void {
    this.stop()
    if (action === 'unauthorized') this.#lifecycle.unauthorized()
    else if (action === 'expired' && this.#lifecycle.expired) this.#lifecycle.expired()
    else this.#lifecycle.reconcile()
  }

  isActive(): boolean {
    return this.#activeMode !== 'none'
  }

  currentStreamId(): string {
    return this.#streamId
  }

  start(mode: 'sse' | 'webtransport'): void {
    this.stop()
    const creds = this.#credentials()
    if (!creds.endpoint) return
    const gen = this.#generation
    if (mode === 'webtransport' && creds.wtUrl && typeof globalThis.WebTransport === 'function') {
      this.#activeMode = 'webtransport'
      void this.#startWebTransport(creds, gen)
      return
    }
    this.#startSse(creds.endpoint, gen)
  }

  stop(): void {
    this.#generation += 1
    this.#streamId = ''
    this.#activeMode = 'none'
    const sse = this.#sse
    this.#sse = null
    sse?.close()
    const wt = this.#wt
    this.#wt = null
    wt?.close()
  }

  async rebindPage(mode: 'sse' | 'webtransport'): Promise<void> {
    if (mode === 'webtransport' || this.#activeMode === 'webtransport') {
      this.start(mode)
      return
    }
    const creds = this.#credentials()
    if (!creds.endpoint) return
    if (this.#activeMode !== 'sse' || this.#sse?.state() !== 'open' || !this.#streamId) {
      this.start(mode)
      return
    }
    const gen = this.#generation
    const headers: HeaderMap = {
      ...buildHeaders(creds),
      'X-Livecell-Stream-Id': this.#streamId,
    }
    try {
      const response = await globalThis.fetch(`${creds.endpoint}/stream/rebind`, {
        method: 'POST',
        credentials: 'same-origin',
        headers,
      })
      if (gen !== this.#generation) return
      if (response.status === 401 || response.status === 403) {
        this.stop()
        this.#lifecycle.unauthorized()
        return
      }
      if (response.ok) {
        const body = (await response.json().catch(() => null)) as { rebound?: boolean } | null
        if (gen !== this.#generation) return
        if (body?.rebound === true) return
      }
    } catch {
      if (gen !== this.#generation) return
    }
    this.start(mode)
  }
}
