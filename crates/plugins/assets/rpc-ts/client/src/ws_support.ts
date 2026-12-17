// WebSocket 传输共享类型、错误常量、帧元数据转换与异步帧收件箱。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import type { Frame, Transport } from './runtime'

export const DISPOSED = 'rpc_disposed'
export const WS_CONNECT_TIMEOUT = 'rpc_ws_connect_timeout'
export const WS_FIRST_FRAME_TIMEOUT = 'rpc_ws_first_frame_timeout'

export interface WsCloseEvent {
  code: number
  reason: string
  wasClean?: boolean
  /** 连接关闭、握手超时、终局错误或 `dispose()` 对应的规范化错误。 */
  error: RpcError
  /** 是否由调用方主动调用 `dispose()` 触发。 */
  disposed: boolean
}

export type WsSubscriptionState = 'subscribing' | 'active' | 'reconnecting' | 'closed'

export interface WsSubscriptionStateEvent {
  /** 订阅 procedure 名称。 */
  name: string
  /** 当前订阅生命周期状态。 */
  state: WsSubscriptionState
  /** 累计断线重订次数（首次订阅为 0）。 */
  attempt: number
  /** 已收到的最后一条可靠序号（若有）。 */
  lastSeq?: number
  /** 触发重连或关闭时的错误（正常结束或主动取消时为空）。 */
  error?: RpcError
}

export interface WsOptions {
  /** 每次建连时求值；有值时作为 `bearer.<token>` 子协议发出，浏览器不能设 `Authorization` 头。 */
  token?: () => string | undefined
  protocols?: string[]
  /** 浏览器 WebSocket 构造器，测试里替换。 */
  socket?: (url: string, protocols: string[]) => WebSocket
  /** 可选握手超时（毫秒）；超时后关闭挂起连接并上报 `WS_CONNECT_TIMEOUT`。 */
  connectTimeoutMs?: number
  /** 可选流首帧超时（毫秒）；仅取消超时订阅，不关闭共用连接上的其他订阅。 */
  streamFirstFrameTimeoutMs?: number
  /** 连接断开、握手超时或 `dispose()` 关闭底层连接时通知调用方。 */
  onClose?: (event: WsCloseEvent) => void
  /** 订阅生命周期与重连状态变化回调。 */
  onSubscriptionState?: (event: WsSubscriptionStateEvent) => void
}

export interface WsTransport extends Transport {
  /** 主动关闭底层 WebSocket 并终止所有在途调用，之后不再发送任何帧或重连。 */
  dispose(reason?: string): void
}

/** 一帧的等待队列：WebSocket 的 message 事件把帧推进来，异步迭代取走。 */
export class Inbox implements AsyncIterator<Frame> {
  private frames: Frame[] = []
  private waiting: { resolve: (result: IteratorResult<Frame>) => void; reject: (error: unknown) => void }[] = []
  private failure: RpcError | undefined
  private ended = false
  private sawFrame = false

  constructor(
    private readonly onEnd?: () => void,
    private readonly onFirstFrame?: () => void,
  ) {}

  push(frame: Frame) {
    if (this.ended) return
    if (!this.sawFrame) {
      this.sawFrame = true
      this.onFirstFrame?.()
    }
    const waiter = this.waiting.shift()
    if (waiter) waiter.resolve({ value: frame, done: false })
    else this.frames.push(frame)
  }

  /** `done` 帧之后没有更多帧；已缓存的帧仍然交出去。 */
  end() {
    this.close()
  }

  fail(error: RpcError) {
    if (this.ended) return
    this.failure = error
    this.close()
  }

  private close() {
    if (this.ended) return
    this.ended = true
    this.onEnd?.()
    while (this.waiting.length) {
      const waiter = this.waiting.shift()!
      if (this.failure) waiter.reject(this.failure)
      else waiter.resolve({ value: undefined, done: true })
    }
  }

  next(): Promise<IteratorResult<Frame>> {
    const frame = this.frames.shift()
    if (frame) return Promise.resolve({ value: frame, done: false })
    if (this.failure) return Promise.reject(this.failure)
    if (this.ended) return Promise.resolve({ value: undefined, done: true })
    return new Promise((resolve, reject) => this.waiting.push({ resolve, reject }))
  }

  return(): Promise<IteratorResult<Frame>> {
    this.close()
    return Promise.resolve({ value: undefined, done: true })
  }

  [Symbol.asyncIterator]() {
    return this
  }
}

/** 上行帧里的调用元数据：与 HTTP 的同名头一一对应。 */
export function wsMeta(headers: Record<string, string> | undefined): Record<string, unknown> {
  const frame: Record<string, unknown> = {}
  for (const [name, value] of Object.entries(headers ?? {})) {
    const header = name.toLowerCase()
    if (header === 'idempotency-key') frame.idempotency_key = value
    else if (header === 'x-password-confirmation') frame.confirmation = value
    else if (header === 'x-kxed-api') {
      const version = Number(value)
      if (Number.isInteger(version)) frame.api_version = version
    }
  }
  return frame
}

/** 终局关闭码：收到后绝不自动重连，直接关闭通道并向活跃订阅/调用抛出明确错误。 */
const TERMINAL_CLOSE: Record<number, { error: string; status: number; message: string }> = {
  1008: { error: 'policy_violation', status: 403, message: 'the WebSocket closed due to policy violation (1008)' },
  4001: { error: 'unauthorized', status: 401, message: 'the WebSocket closed as unauthorized (4001)' },
  4002: { error: 'session_replaced', status: 409, message: 'the WebSocket session was replaced (4002)' },
}

export function terminalClose(event: { code: number; reason?: string }): RpcError | undefined {
  const spec = TERMINAL_CLOSE[event.code]
  if (!spec) return undefined
  return new RpcError(spec.status, { error: spec.error, message: event.reason ? `${spec.message}: ${event.reason}` : spec.message })
}

export function abortReason(signal: AbortSignal): unknown {
  if (signal.reason !== undefined) return signal.reason
  if (typeof DOMException === 'function') return new DOMException('The operation was aborted.', 'AbortError')
  return Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' })
}

export function disposedError(reason?: string): RpcError {
  return new RpcError(0, { error: DISPOSED, code: DISPOSED, message: reason ? `the WebSocket transport was disposed: ${reason}` : 'the WebSocket transport was disposed' })
}

export function connectTimeoutError(ms: number): RpcError {
  return new RpcError(0, { error: WS_CONNECT_TIMEOUT, code: WS_CONNECT_TIMEOUT, message: `the WebSocket handshake timed out after ${ms}ms` })
}

export function firstFrameTimeoutError(name: string, ms: number): RpcError {
  return new RpcError(0, { error: WS_FIRST_FRAME_TIMEOUT, code: WS_FIRST_FRAME_TIMEOUT, message: `${name}: stream first frame timed out after ${ms}ms` })
}

export function normalizeErrorBody(payload: unknown): ErrorBody {
  return (payload ?? { error: 'rpc_failed', message: 'the call failed' }) as ErrorBody
}
