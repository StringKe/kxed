import { computeBackoffDelay } from '#runtime/transport/client-types'
import type { BidirectionalClient, ClientState, HeaderMap, RetryPolicy, Unsubscribe } from '#runtime/transport/client-types'

export interface WsClientOptions {
  url: string
  protocols?: string | string[]
  retry?: RetryPolicy
  heartbeatMs?: number
  heartbeatPayload?: string | (() => string)
  parseJson?: boolean
  rebindHandler?: (headers: HeaderMap, client: WsClient) => void | Promise<void>
  WebSocket?: typeof globalThis.WebSocket
  setTimeout?: typeof globalThis.setTimeout
  clearTimeout?: typeof globalThis.clearTimeout
  setInterval?: typeof globalThis.setInterval
  clearInterval?: typeof globalThis.clearInterval
}

export class WsClient<TOut = unknown, TIn = unknown> implements BidirectionalClient<TOut, TIn> {
  readonly protocol = 'ws'
  readonly url: string
  private currentState: ClientState = 'idle'
  private readonly stateListeners = new Set<(state: ClientState) => void>()
  private readonly messageListeners = new Set<(message: TIn) => void>()
  private readonly errorListeners = new Set<(error: unknown) => void>()
  private readonly openListeners = new Set<() => void>()
  private readonly setTimer: typeof globalThis.setTimeout
  private readonly clearTimer: typeof globalThis.clearTimeout
  private readonly setIntervalFn: typeof globalThis.setInterval
  private readonly clearIntervalFn: typeof globalThis.clearInterval
  private readonly parseJson: boolean
  private socket: WebSocket | null = null
  private reconnectTimer: ReturnType<typeof globalThis.setTimeout> | null = null
  private heartbeatTimer: ReturnType<typeof globalThis.setInterval> | null = null
  private attempt = 0
  private manualClosed = false
  private lastRebindHeaders: HeaderMap | null = null

  constructor(private readonly options: WsClientOptions) {
    this.url = options.url
    this.parseJson = options.parseJson ?? true
    this.setTimer = options.setTimeout ?? globalThis.setTimeout.bind(globalThis)
    this.clearTimer = options.clearTimeout ?? globalThis.clearTimeout.bind(globalThis)
    this.setIntervalFn = options.setInterval ?? globalThis.setInterval.bind(globalThis)
    this.clearIntervalFn = options.clearInterval ?? globalThis.clearInterval.bind(globalThis)
  }

  state(): ClientState {
    return this.currentState
  }

  onState(listener: (state: ClientState) => void): Unsubscribe {
    this.stateListeners.add(listener)
    return () => {
      this.stateListeners.delete(listener)
    }
  }

  onMessage(listener: (message: TIn) => void): Unsubscribe {
    this.messageListeners.add(listener)
    return () => {
      this.messageListeners.delete(listener)
    }
  }

  onError(listener: (error: unknown) => void): Unsubscribe {
    this.errorListeners.add(listener)
    return () => {
      this.errorListeners.delete(listener)
    }
  }

  onOpen(listener: () => void): Unsubscribe {
    this.openListeners.add(listener)
    return () => {
      this.openListeners.delete(listener)
    }
  }

  connect(): void {
    if (this.currentState === 'connecting' || this.currentState === 'open') return
    this.manualClosed = false
    this.clearReconnectTimer()
    this.attempt = 0
    this.openSocket()
  }

  send(payload: TOut): boolean {
    if (this.currentState !== 'open' || !this.socket || this.socket.readyState !== 1) return false
    const frame = typeof payload === 'string' || payload instanceof ArrayBuffer || ArrayBuffer.isView(payload) || (typeof Blob !== 'undefined' && payload instanceof Blob) ? payload : JSON.stringify(payload)
    try {
      this.socket.send(frame as Parameters<WebSocket['send']>[0])
      return true
    } catch (error) {
      this.emitError(error)
      return false
    }
  }

  async rebind(headers: HeaderMap): Promise<void> {
    this.lastRebindHeaders = { ...headers }
    if (this.currentState !== 'open') return
    if (this.options.rebindHandler) {
      await this.options.rebindHandler(this.lastRebindHeaders, this as unknown as WsClient)
      return
    }
    this.send({ type: 'rebind', headers: this.lastRebindHeaders } as unknown as TOut)
  }

  close(code?: number, reason?: string): void {
    if (this.currentState === 'closed') return
    this.manualClosed = true
    this.clearReconnectTimer()
    this.stopHeartbeat()
    const socket = this.socket
    this.socket = null
    if (socket && socket.readyState < 2) {
      if (typeof code === 'number') socket.close(code, reason)
      else socket.close()
    }
    this.setState('closed')
  }

  private openSocket(): void {
    if (this.manualClosed) return
    this.setState(this.attempt === 0 ? 'connecting' : 'reconnecting')
    const WsCtor = this.options.WebSocket ?? globalThis.WebSocket
    if (typeof WsCtor !== 'function') {
      this.emitError(new Error('WebSocket is not available in this runtime'))
      this.setState('closed')
      return
    }

    let candidate: WebSocket
    try {
      const targetUrl = resolveWsUrl(this.url)
      candidate = this.options.protocols ? new WsCtor(targetUrl, this.options.protocols) : new WsCtor(targetUrl)
    } catch (error) {
      this.emitError(error)
      this.scheduleReconnect(error)
      return
    }

    this.socket = candidate
    candidate.addEventListener('open', () => {
      if (this.socket !== candidate || this.manualClosed) return
      this.attempt = 0
      this.setState('open')
      this.startHeartbeat()
      if (this.lastRebindHeaders) void this.rebind(this.lastRebindHeaders)
      for (const listener of this.openListeners) listener()
    })

    candidate.addEventListener('message', (event) => {
      if (this.socket !== candidate) return
      const payload = this.decodePayload((event as MessageEvent).data)
      for (const listener of this.messageListeners) listener(payload)
    })

    candidate.addEventListener('error', (event) => {
      if (this.socket !== candidate) return
      this.emitError(event)
    })

    candidate.addEventListener('close', (event) => {
      if (this.socket !== candidate) return
      this.socket = null
      this.stopHeartbeat()
      if (this.manualClosed) {
        this.setState('closed')
        return
      }
      this.scheduleReconnect(event)
    })
  }

  private decodePayload(data: unknown): TIn {
    if (!this.parseJson || typeof data !== 'string') return data as TIn
    try {
      return JSON.parse(data) as TIn
    } catch {
      return data as TIn
    }
  }

  private startHeartbeat(): void {
    this.stopHeartbeat()
    const interval = this.options.heartbeatMs
    if (!interval || interval <= 0) return
    this.heartbeatTimer = this.setIntervalFn(() => {
      if (this.currentState !== 'open') return
      const payload = typeof this.options.heartbeatPayload === 'function' ? this.options.heartbeatPayload() : (this.options.heartbeatPayload ?? '{"type":"ping"}')
      this.send(payload as unknown as TOut)
    }, interval)
  }

  private stopHeartbeat(): void {
    if (this.heartbeatTimer !== null) {
      this.clearIntervalFn(this.heartbeatTimer)
      this.heartbeatTimer = null
    }
  }

  private scheduleReconnect(error: unknown): void {
    if (this.manualClosed || this.reconnectTimer !== null) return
    const policy = this.options.retry
    const maxAttempts = policy?.maxAttempts ?? Number.POSITIVE_INFINITY
    if (this.attempt >= maxAttempts || (policy?.shouldRetry && !policy.shouldRetry(error, this.attempt))) {
      this.setState('closed')
      return
    }
    const delay = computeBackoffDelay(this.attempt, policy)
    this.attempt += 1
    this.setState('reconnecting')
    this.reconnectTimer = this.setTimer(() => {
      this.reconnectTimer = null
      this.openSocket()
    }, delay)
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      this.clearTimer(this.reconnectTimer)
      this.reconnectTimer = null
    }
  }

  private setState(next: ClientState): void {
    if (this.currentState === next) return
    this.currentState = next
    for (const listener of this.stateListeners) listener(next)
  }

  private emitError(error: unknown): void {
    for (const listener of this.errorListeners) listener(error)
  }
}

function resolveWsUrl(raw: string): string {
  if (/^wss?:\/\//i.test(raw)) return raw
  const base = typeof globalThis.location?.href === 'string' ? globalThis.location.href : undefined
  if (!base) return raw
  const url = new URL(raw, base)
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
  return url.toString()
}

export function createWsClient<TOut = unknown, TIn = unknown>(options: WsClientOptions): WsClient<TOut, TIn> {
  return new WsClient<TOut, TIn>(options)
}
