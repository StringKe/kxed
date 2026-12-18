import { ensureBundle } from '../assets/builtin'
import { SseClient, SseHttpError } from '../clients/sse-client'
import type { HeaderMap, SseEvent } from '../clients/types'
import type { WebTransportClient } from '../clients/webtransport-client'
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

function isHealthySseFrame(event: SseEvent): boolean {
  if (event.event === UNAUTHORIZED_EVENT || !event.data) return false
  try {
    const parsed = JSON.parse(event.data) as Record<string, unknown> | null
    if (!parsed || typeof parsed !== 'object') return false
    if (parsed.error) return false
    if (Array.isArray(parsed.effects) && parsed.effects.some((effect: any) => effect?.kind === 'remount')) return false
    return true
  } catch {
    return false
  }
}

export class SsePushTransport {
  private sse: SseClient | null = null
  private wt: WebTransportClient | null = null
  private activeMode: 'none' | 'sse' | 'webtransport' = 'none'
  private streamId = ''
  private generation = 0

  constructor(
    private readonly credentials: () => PushPageCredentials,
    private readonly receive: TransportReceiver,
    private readonly lifecycle: SsePushLifecycle,
  ) {}

  isActive(): boolean {
    return this.activeMode !== 'none'
  }

  currentStreamId(): string {
    return this.streamId
  }

  start(mode: 'sse' | 'webtransport'): void {
    this.stop()
    const creds = this.credentials()
    if (!creds.endpoint) return
    const gen = this.generation
    if (mode === 'webtransport' && creds.wtUrl && typeof globalThis.WebTransport === 'function') {
      this.activeMode = 'webtransport'
      void this.startWebTransport(creds, gen)
      return
    }
    this.startSse(creds.endpoint, gen)
  }

  stop(): void {
    this.generation += 1
    this.streamId = ''
    this.activeMode = 'none'
    const sse = this.sse
    this.sse = null
    sse?.close()
    const wt = this.wt
    this.wt = null
    wt?.close()
  }

  async rebindPage(mode: 'sse' | 'webtransport'): Promise<void> {
    if (mode === 'webtransport' || this.activeMode === 'webtransport') {
      this.start(mode)
      return
    }
    const creds = this.credentials()
    if (!creds.endpoint) return
    if (this.activeMode !== 'sse' || this.sse?.state() !== 'open' || !this.streamId) {
      this.start(mode)
      return
    }
    const gen = this.generation
    const headers: HeaderMap = {
      ...this.buildHeaders(creds),
      'X-Livecell-Stream-Id': this.streamId,
    }
    try {
      const response = await globalThis.fetch(`${creds.endpoint}/stream/rebind`, {
        method: 'POST',
        credentials: 'same-origin',
        headers,
      })
      if (gen !== this.generation) return
      if (response.status === 401 || response.status === 403) {
        this.stop()
        this.lifecycle.unauthorized()
        return
      }
      if (response.ok) {
        const body = (await response.json().catch(() => null)) as { rebound?: boolean } | null
        if (gen !== this.generation) return
        if (body?.rebound === true) return
      }
    } catch {
      if (gen !== this.generation) return
    }
    this.start(mode)
  }

  private startSse(endpoint: string, gen: number): void {
    const client = new SseClient({
      url: `${endpoint}/stream`,
      headers: () => this.buildHeaders(this.credentials()),
      retry: { baseDelayMs: 500, maxDelayMs: 30_000 },
      idleTimeoutMs: SSE_IDLE_TIMEOUT_MS,
      isHealthyEvent: isHealthySseFrame,
      fetch: async (input, init) => {
        const response = await globalThis.fetch(input, init)
        if (gen === this.generation && response.ok) {
          this.streamId = response.headers?.get('x-livecell-stream-id') ?? ''
        }
        return response
      },
    })
    client.onState((state) => {
      if (gen === this.generation && state === 'open') this.lifecycle.connected?.()
    })
    client.onMessage((event) => this.handleSseEvent(event, gen))
    client.onError((error) => {
      if (gen !== this.generation) return
      if (error instanceof SseHttpError && (error.status === 401 || error.status === 403)) {
        this.stop()
        this.lifecycle.unauthorized()
        return
      }
      this.lifecycle.malformed(error)
    })
    this.sse = client
    this.activeMode = 'sse'
    client.connect()
  }

  private async startWebTransport(creds: PushPageCredentials, gen: number) {
    if (!window.Kxed?.clients?.WebTransportClient) {
      await ensureBundle('clients').catch(() => {})
      if (gen !== this.generation) return
    }
    const Wt = window.Kxed?.clients?.WebTransportClient
    if (!Wt?.isSupported()) return this.startSse(creds.endpoint, gen)
    // 握手失败时 WebTransportClient 自己吞掉错误并重试，connect() 照常返回：回落必须挂在状态上。
    // 只有从未连上过才放弃重试；已连上后的断线仍由客户端重连。
    let opened = false
    const client = new Wt({ url: creds.wtUrl, retry: { shouldRetry: () => opened } })
    const fallback = () => {
      if (gen !== this.generation) return
      this.stop()
      this.startSse(creds.endpoint, this.generation)
    }
    client.onState((state) => {
      if (gen !== this.generation) return
      if (state === 'open') {
        opened = true
        this.lifecycle.connected?.()
      } else if (state === 'closed') fallback()
    })
    client.onMessage((message) => {
      if (gen !== this.generation) return
      if (typeof message === 'string') {
        this.forwardPayload(message)
        return
      }
      if (message && typeof message === 'object') {
        void this.receive(message)
      }
    })
    client.onError((error) => {
      if (gen !== this.generation) return
      this.lifecycle.malformed(error)
    })
    this.wt = client
    void client.connect().catch((error) => {
      if (gen !== this.generation) return
      this.lifecycle.malformed(error)
      fallback()
    })
  }

  private handleSseEvent(event: SseEvent, gen: number): void {
    if (gen !== this.generation) return
    if (event.event === UNAUTHORIZED_EVENT) {
      this.stop()
      this.lifecycle.unauthorized()
      return
    }
    if (!event.data) return
    this.forwardPayload(event.data)
  }

  private forwardPayload(raw: string): void {
    let parsed: unknown
    try {
      parsed = JSON.parse(raw)
    } catch (error) {
      this.lifecycle.malformed(error)
      return
    }
    if (parsed && typeof parsed === 'object') {
      const record = parsed as Record<string, unknown>
      const err = record.error as { code?: string; message?: string } | null | undefined
      const hasRemount = Array.isArray(record.effects) && record.effects.some((effect: any) => effect?.kind === 'remount')
      if (hasRemount) {
        this.stop()
        this.lifecycle.reconcile()
        return
      }
      if (record.event_id === SSE_CONNECT_EVENT_ID) {
        if (err) {
          if (err.code === 'unauthorized') {
            this.stop()
            this.lifecycle.unauthorized()
            return
          }
          if (err.code === 'page_gone') {
            this.stop()
            if (this.lifecycle.expired) this.lifecycle.expired()
            else this.lifecycle.reconcile()
            return
          }
          if (err.code === 'revision_conflict' || err.code === 'topic_lagged') {
            this.stop()
            this.lifecycle.reconcile()
            return
          }
          this.lifecycle.malformed(new Error(err.message || `Livecell SSE connect error: ${err.code || 'unknown'}`))
          return
        }
        delete record.event_id
      } else if (err?.code === 'unauthorized') {
        this.stop()
        this.lifecycle.unauthorized()
        return
      } else if (err?.code === 'page_gone') {
        this.stop()
        if (this.lifecycle.expired) this.lifecycle.expired()
        else this.lifecycle.reconcile()
        return
      } else if (err?.code === 'topic_lagged') {
        this.stop()
        this.lifecycle.reconcile()
        return
      }
      void this.receive(record)
    }
  }

  private buildHeaders(creds: PushPageCredentials): HeaderMap {
    const headers: HeaderMap = {
      'X-Livecell-Page': creds.page,
      'X-Livecell-Connection': creds.connection,
      'X-Livecell-Csrf': creds.csrf,
      'X-Livecell-Revision': String(creds.revision),
    }
    if (creds.guard) headers['X-Livecell-Guard'] = creds.guard
    return headers
  }
}
