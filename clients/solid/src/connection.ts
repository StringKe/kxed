import { clamp } from 'es-toolkit/math'
import { delay } from 'es-toolkit/promise'
import { createRoot, createSignal, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'
import { getRpcErrorCode, type AbortSignalLike, type CallOptions, type FrameStream, type Transport } from './types.js'

export type ConnectionStatus = 'disconnected' | 'connecting' | 'connected' | 'reconnecting'

export type RpcTransport = Transport
export type RpcCallOptions = CallOptions
export type RpcFrameStream = FrameStream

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
  /** 单次探测的超时毫秒数，默认 10000。 */
  probeTimeoutMs?: number
}

export type DisconnectListener = (error?: unknown) => void
export type ReconnectListener = (attempt: number) => void | Promise<void>
export type RecoverListener = () => void | Promise<void>

export interface ConnectionOptions {
  transport: Transport
  syncClock?: ClockSyncProvider
  now?: () => number
  sleep?: (ms: number) => Promise<void>
  reconnect?: ReconnectPolicy
  onDisconnect?: DisconnectListener
  onReconnect?: ReconnectListener
  onRecover?: RecoverListener
}

export type GameConnectionOptions = ConnectionOptions

function defaultSleep(ms: number): Promise<void> {
  return typeof setTimeout === 'function' ? delay(ms) : Promise.resolve()
}

function isDisconnectError(error: unknown): boolean {
  const code = getRpcErrorCode(error)
  if (code === 'rpc_disconnected' || code === 'unavailable') return true
  if (!error || typeof error !== 'object') return false
  const record = error as { status?: unknown }
  return record.status === 503
}

/** 通用连接与时钟同步状态层：封装连接态 Signal、服务端时钟偏移校准（serverNow）与断线重连恢复钩子。 */
export class Connection {
  private readonly transport: Transport
  private readonly syncClockProvider?: ClockSyncProvider
  private readonly now: () => number
  private readonly sleep: (ms: number) => Promise<void>
  private readonly maxAttempts: number
  private readonly baseDelayMs: number
  private readonly maxDelayMs: number
  private readonly probeTimeoutMs: number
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

  private activeReconnect: Promise<boolean> | null = null
  private disposed = false

  constructor(options: ConnectionOptions) {
    this.transport = options.transport
    this.syncClockProvider = options.syncClock
    this.now = options.now ?? (() => Date.now())
    this.sleep = options.sleep ?? defaultSleep
    this.maxAttempts = Math.max(1, options.reconnect?.maxAttempts ?? 5)
    this.baseDelayMs = Math.max(0, options.reconnect?.baseDelayMs ?? 300)
    this.maxDelayMs = Math.max(this.baseDelayMs, options.reconnect?.maxDelayMs ?? 5000)
    this.probeTimeoutMs = Math.max(1, options.reconnect?.probeTimeoutMs ?? 10000)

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
    flushWrite(() => {
      this.setRttMs(Math.round(safeRtt))
      this.setClockOffsetMs(offsetMs)
    })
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
    flushWrite(() => this.setStatus('connecting'))
  }

  markConnected(): void {
    const wasDisconnected = this.status() === 'reconnecting' || this.status() === 'disconnected'
    flushWrite(() => {
      this.setStatus('connected')
      this.setReconnectAttempt(0)
      this.setLastError(undefined)
    })
    if (wasDisconnected) {
      for (const listener of this.recoverListeners) {
        void listener()
      }
    }
  }

  markDisconnected(error?: unknown): void {
    flushWrite(() => {
      this.setLastError(error)
      if (this.status() !== 'disconnected') {
        this.setStatus('disconnected')
      }
    })
    for (const listener of this.disconnectListeners) {
      listener(error)
    }
  }

  async call<T = unknown>(name: string, input?: unknown, options: CallOptions = {}): Promise<T> {
    if (this.status() === 'disconnected') {
      flushWrite(() => this.setStatus('connecting'))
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

  async stream(name: string, input?: unknown, options: CallOptions = {}): Promise<FrameStream> {
    if (this.status() === 'disconnected') {
      flushWrite(() => this.setStatus('connecting'))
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

  /** 探测请求挂起时状态会永远停在「重连中」，所以每次尝试都限时并中止底层请求。 */
  private async withProbeTimeout(run: (signal: AbortSignal) => Promise<void>): Promise<void> {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout> | undefined
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller.abort()
        reject(new Error(`reconnect probe timed out after ${this.probeTimeoutMs}ms`))
      }, this.probeTimeoutMs)
    })
    try {
      await Promise.race([run(controller.signal), timeout])
    } finally {
      clearTimeout(timer)
    }
  }

  /** 按指数退避重试探测恢复连接，成功后同步时钟并触发恢复回调。 */
  async reconnect(probe?: () => Promise<void>): Promise<boolean> {
    if (this.disposed) return false
    if (this.activeReconnect && !probe) return this.activeReconnect

    const task = (async () => {
      flushWrite(() => this.setStatus('reconnecting'))

      for (let attempt = 1; attempt <= this.maxAttempts; attempt += 1) {
        if (this.disposed) return false
        flushWrite(() => this.setReconnectAttempt(attempt))
        for (const listener of this.reconnectListeners) {
          await listener(attempt)
        }

        try {
          await this.withProbeTimeout(async (signal) => {
            if (probe) {
              await probe()
            } else if (this.syncClockProvider) {
              await this.syncClock(signal)
            }
          })
          flushWrite(() => {
            this.setStatus('connected')
            this.setReconnectAttempt(0)
            this.setLastError(undefined)
          })
          for (const listener of this.recoverListeners) {
            await listener()
          }
          return true
        } catch (error) {
          flushWrite(() => this.setLastError(error))
          if (attempt < this.maxAttempts) {
            const backoffMs = clamp(this.baseDelayMs * 2 ** (attempt - 1), 0, this.maxDelayMs)
            if (backoffMs > 0) await this.sleep(backoffMs)
          }
        }
      }

      this.markDisconnected(this.lastError())
      return false
    })()

    this.activeReconnect = task
    try {
      return await task
    } finally {
      if (this.activeReconnect === task) {
        this.activeReconnect = null
      }
    }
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

export function createConnection(options: ConnectionOptions): Connection {
  return new Connection(options)
}

export { Connection as GameConnection, createConnection as createGameConnection }
