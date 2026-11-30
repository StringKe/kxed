import { createRoot, createSignal, type Accessor } from 'solid-js'

export type ConnectionStatus = 'disconnected' | 'connecting' | 'connected' | 'reconnecting'

export interface AbortSignalLike {
  readonly aborted: boolean
  addEventListener?(type: 'abort', listener: () => void, options?: { once?: boolean }): void
  removeEventListener?(type: 'abort', listener: () => void): void
}

export interface RpcCallOptions {
  signal?: AbortSignalLike
  headers?: Record<string, string>
}

export type RpcFrame =
  | { kind: 'item'; payload: unknown; seq?: number }
  | { kind: 'error'; payload: unknown }
  | { kind: 'done' }

export interface RpcFrameStream {
  kind?: 'query' | 'mutation' | 'subscription'
  single?: { value: unknown }
  frames: AsyncIterator<RpcFrame>
}

/** 与 `kxed-rpc.ts` 生成的 `Transport` 结构化兼容的通用传输契约。 */
export interface RpcTransport {
  call(name: string, input: unknown, options: RpcCallOptions): Promise<unknown>
  stream(name: string, input: unknown, options: RpcCallOptions): Promise<RpcFrameStream>
}

export interface ClockSyncSample {
  serverTimeMs: number
  rttMs: number
  offsetMs: number
}

export type ClockSyncProvider = (signal?: AbortSignalLike) => Promise<number>

export interface ReconnectPolicy {
  maxAttempts?: number
  baseDelayMs?: number
  maxDelayMs?: number
}

export type DisconnectListener = (error?: unknown) => void
export type ReconnectListener = (attempt: number) => void | Promise<void>
export type RecoverListener = () => void | Promise<void>

export interface GameConnectionOptions {
  transport: RpcTransport
  syncClock?: ClockSyncProvider
  now?: () => number
  sleep?: (ms: number) => Promise<void>
  reconnect?: ReconnectPolicy
  onDisconnect?: DisconnectListener
  onReconnect?: ReconnectListener
  onRecover?: RecoverListener
}

interface GlobalSleepHost {
  setTimeout?: (callback: () => void, ms: number) => unknown
}

function defaultSleep(ms: number): Promise<void> {
  const host = globalThis as unknown as GlobalSleepHost
  if (typeof host.setTimeout !== 'function') {
    return Promise.resolve()
  }
  return new Promise((resolve) => {
    host.setTimeout?.(resolve, ms)
  })
}

function isDisconnectError(error: unknown): boolean {
  if (!error || typeof error !== 'object') return false
  const record = error as { code?: unknown; message?: unknown }
  return record.code === 'rpc_disconnected'
}

/** 通用连接与时钟同步状态层：封装连接态 Signal、服务端时钟校准与重连恢复钩子。 */
export class GameConnection {
  private readonly transport: RpcTransport
  private readonly syncClockProvider?: ClockSyncProvider
  private readonly now: () => number
  private readonly sleep: (ms: number) => Promise<void>
  private readonly maxAttempts: number
  private readonly baseDelayMs: number
  private readonly maxDelayMs: number
  private readonly disposeRoot: () => void

  private readonly disconnectListeners = new Set<DisconnectListener>()
  private readonly reconnectListeners = new Set<ReconnectListener>()
  private readonly recoverListeners = new Set<RecoverListener>()

  private readonly setStatus: (value: ConnectionStatus) => void
  private readonly setClockOffsetMs: (value: number) => void
  private readonly setRttMs: (value: number) => void
  private readonly setReconnectAttempt: (value: number) => void
  private readonly setLastError: (value: unknown) => void

  readonly status: Accessor<ConnectionStatus>
  readonly clockOffsetMs: Accessor<number>
  readonly rttMs: Accessor<number>
  readonly reconnectAttempt: Accessor<number>
  readonly lastError: Accessor<unknown>

  private disposed = false

  constructor(options: GameConnectionOptions) {
    this.transport = options.transport
    this.syncClockProvider = options.syncClock
    this.now = options.now ?? (() => Date.now())
    this.sleep = options.sleep ?? defaultSleep
    this.maxAttempts = Math.max(1, options.reconnect?.maxAttempts ?? 5)
    this.baseDelayMs = Math.max(0, options.reconnect?.baseDelayMs ?? 300)
    this.maxDelayMs = Math.max(this.baseDelayMs, options.reconnect?.maxDelayMs ?? 5000)

    if (options.onDisconnect) this.disconnectListeners.add(options.onDisconnect)
    if (options.onReconnect) this.reconnectListeners.add(options.onReconnect)
    if (options.onRecover) this.recoverListeners.add(options.onRecover)

    let disposeFn = () => {}
    const signals = createRoot((dispose) => {
      disposeFn = dispose
      const [status, setStatus] = createSignal<ConnectionStatus>('disconnected')
      const [clockOffsetMs, setClockOffsetMs] = createSignal(0)
      const [rttMs, setRttMs] = createSignal(0)
      const [reconnectAttempt, setReconnectAttempt] = createSignal(0)
      const [lastError, setLastError] = createSignal<unknown>(undefined)
      return {
        status,
        setStatus,
        clockOffsetMs,
        setClockOffsetMs,
        rttMs,
        setRttMs,
        reconnectAttempt,
        setReconnectAttempt,
        lastError,
        setLastError,
      }
    })

    this.disposeRoot = disposeFn
    this.status = signals.status
    this.setStatus = signals.setStatus
    this.clockOffsetMs = signals.clockOffsetMs
    this.setClockOffsetMs = signals.setClockOffsetMs
    this.rttMs = signals.rttMs
    this.setRttMs = signals.setRttMs
    this.reconnectAttempt = signals.reconnectAttempt
    this.setReconnectAttempt = signals.setReconnectAttempt
    this.lastError = signals.lastError
    this.setLastError = signals.setLastError
  }

  /** 返回按服务端时钟偏移校准后的当前毫秒时间戳。 */
  serverNow(): number {
    return Math.round(this.now() + this.clockOffsetMs())
  }

  /** 根据单次服务端时间戳与往返时延（RTT）计算并更新本地时钟偏移。 */
  applyClockSample(serverTimeMs: number, rttMs = 0): ClockSyncSample {
    const safeRtt = Math.max(0, rttMs)
    const midpointLocal = this.now() - safeRtt / 2
    const offsetMs = Math.round(serverTimeMs - midpointLocal)
    this.setRttMs(Math.round(safeRtt))
    this.setClockOffsetMs(offsetMs)
    return { serverTimeMs, rttMs: Math.round(safeRtt), offsetMs }
  }

  async syncClock(signal?: AbortSignalLike): Promise<ClockSyncSample> {
    if (!this.syncClockProvider) {
      throw new Error('syncClock provider is not configured')
    }
    const startMs = this.now()
    const serverTimeMs = await this.syncClockProvider(signal)
    const endMs = this.now()
    return this.applyClockSample(serverTimeMs, Math.max(0, endMs - startMs))
  }

  markConnecting(): void {
    this.setStatus('connecting')
  }

  markConnected(): void {
    const wasDisconnected = this.status() === 'reconnecting' || this.status() === 'disconnected'
    this.setStatus('connected')
    this.setReconnectAttempt(0)
    this.setLastError(undefined)
    if (wasDisconnected) {
      for (const listener of this.recoverListeners) {
        void listener()
      }
    }
  }

  markDisconnected(error?: unknown): void {
    this.setLastError(error)
    if (this.status() !== 'disconnected') {
      this.setStatus('disconnected')
    }
    for (const listener of this.disconnectListeners) {
      listener(error)
    }
  }

  async call<T = unknown>(name: string, input?: unknown, options: RpcCallOptions = {}): Promise<T> {
    if (this.status() === 'disconnected') {
      this.setStatus('connecting')
    }
    try {
      const result = await this.transport.call(name, input, options)
      if (this.status() !== 'connected') {
        this.markConnected()
      }
      return result as T
    } catch (error) {
      if (isDisconnectError(error)) {
        this.markDisconnected(error)
      }
      throw error
    }
  }

  async stream(name: string, input?: unknown, options: RpcCallOptions = {}): Promise<RpcFrameStream> {
    if (this.status() === 'disconnected') {
      this.setStatus('connecting')
    }
    try {
      const stream = await this.transport.stream(name, input, options)
      if (this.status() !== 'connected') {
        this.markConnected()
      }
      return stream
    } catch (error) {
      if (isDisconnectError(error)) {
        this.markDisconnected(error)
      }
      throw error
    }
  }

  /** 按指数退避重试探测恢复连接，成功后同步时钟并触发恢复回调。 */
  async reconnect(probe?: () => Promise<void>): Promise<boolean> {
    if (this.disposed) return false
    this.setStatus('reconnecting')

    for (let attempt = 1; attempt <= this.maxAttempts; attempt += 1) {
      if (this.disposed) return false
      this.setReconnectAttempt(attempt)
      for (const listener of this.reconnectListeners) {
        await listener(attempt)
      }

      try {
        if (probe) {
          await probe()
        } else if (this.syncClockProvider) {
          await this.syncClock()
        }
        this.setStatus('connected')
        this.setReconnectAttempt(0)
        this.setLastError(undefined)
        for (const listener of this.recoverListeners) {
          await listener()
        }
        return true
      } catch (error) {
        this.setLastError(error)
        if (attempt < this.maxAttempts) {
          const delay = Math.min(this.maxDelayMs, this.baseDelayMs * 2 ** (attempt - 1))
          if (delay > 0) await this.sleep(delay)
        }
      }
    }

    this.markDisconnected(this.lastError())
    return false
  }

  onDisconnect(listener: DisconnectListener): () => void {
    this.disconnectListeners.add(listener)
    return () => {
      this.disconnectListeners.delete(listener)
    }
  }

  onReconnect(listener: ReconnectListener): () => void {
    this.reconnectListeners.add(listener)
    return () => {
      this.reconnectListeners.delete(listener)
    }
  }

  onRecover(listener: RecoverListener): () => void {
    this.recoverListeners.add(listener)
    return () => {
      this.recoverListeners.delete(listener)
    }
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.disconnectListeners.clear()
    this.reconnectListeners.clear()
    this.recoverListeners.clear()
    this.disposeRoot()
  }
}

export function createGameConnection(options: GameConnectionOptions): GameConnection {
  return new GameConnection(options)
}
