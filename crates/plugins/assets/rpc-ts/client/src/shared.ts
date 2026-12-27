// 传输层共享类型、错误规范化、离线/426 辅助与 SSE/背压帧队列。
import { isRpcError, RpcError } from './errors'
import type { ErrorBody } from './errors'

export type ProcedureKind = 'query' | 'mutation' | 'subscription'
export interface ProcedureInfo {
  kind: ProcedureKind
  stream: boolean
  idempotent?: boolean
}
/** 无 `seq` 流在首帧超时或首条数据总预算超时后的结束方式。 */
export type WsUnsequencedTimeoutMode = 'error' | 'complete'
/** 无 `seq` 流收到 `done` 帧时的处理方式。 */
export type WsUnsequencedDoneMode = 'complete' | 'error' | 'resubscribe'
/** 无 `seq` 流遇到可恢复错误时的处理方式。 */
export type WsUnsequencedErrorMode = 'error' | 'resubscribe'
/** 无 `seq` 流（未收到可靠 `seq` 的订阅）的显式超时、`done` 与可恢复错误重订策略。 */
export interface WsUnsequencedStreamPolicy {
  onTimeout?: WsUnsequencedTimeoutMode
  onDone?: WsUnsequencedDoneMode
  onRecoverableError?: WsUnsequencedErrorMode
  isRecoverableError?: (error: RpcError) => boolean
  /** 整条订阅生命周期内累计的重订次数上限，收到数据不清零；不填或小于等于 0 表示不限。重订间隔用 `WsOptions.reconnect` 的退避。 */
  maxResubscribeAttempts?: number
}
export interface CallOptions {
  signal?: AbortSignal
  headers?: Record<string, string>
  /** 单次订阅从开始连接（握手前）到收到首条 `item` 数据的总预算（毫秒）；仅对流/订阅生效。 */
  firstItemBudgetMs?: number
  /** 单次无 `seq` 流的显式超时、`done` 与可恢复错误重订策略；覆写传输层默认配置。 */
  unsequenced?: WsUnsequencedStreamPolicy
}
/** 可靠订阅的 item 带 `seq`；`epoch` 是主题代际，续传时一并带回，服务端据它发现主题已重置。 */
export type Frame = { kind: 'item'; payload: unknown; seq?: number; epoch?: string } | { kind: 'error'; payload: ErrorBody } | { kind: 'done' }
/** 一次流式调用的帧；`kind` 来自响应，页面脚本没有描述时据它决定断线后是否重调；响应是一个值时另放在 `single`。 */
export interface FrameStream {
  kind?: ProcedureKind
  single?: { value: unknown }
  /** 传输发出时分不清响应是值还是流（WebSocket 的帧不带形状）；没有描述的 `await` 按帧判断：一条 `item` 后接 `done` 即为值。 */
  unshaped?: boolean
  /** 传输层已按显式策略处理重订或终止时设为 `true`，外层 `iterate` 不再擅自重连。 */
  noAutoReconnect?: boolean
  frames: AsyncIterator<Frame>
}

/** 协议只有一种，各类传输实现均实现该接口。 */
export interface Transport {
  call(name: string, input: unknown, options: CallOptions): Promise<unknown>
  stream(name: string, input: unknown, options: CallOptions): Promise<FrameStream>
}

export const DISCONNECTED = 'rpc_disconnected'
export const INVALID_RESPONSE = 'rpc_invalid_response'
export const WS_CONNECT_TIMEOUT = 'rpc_ws_connect_timeout'
/** 每消费这么多帧确认一次，与 Rust 侧 256 帧的未确认窗口配合。 */
export const ACK_EVERY = 32

function errorMessage(reason: unknown): string {
  if (reason instanceof Error) return reason.message
  if (typeof reason === 'object' && reason !== null && typeof (reason as { message?: unknown }).message === 'string') {
    return (reason as { message: string }).message
  }
  return String(reason)
}

function errorCause(reason: unknown): unknown {
  if (reason instanceof Error) return reason
  if (typeof reason === 'object' && reason !== null && typeof (reason as { name?: unknown }).name === 'string') return reason
  return undefined
}

/** 连接中途断开：所有传输都用同一个码，`iterate` 据此决定重连。 */
export function disconnected(reason: unknown, status = 0): RpcError {
  return new RpcError(status, { error: DISCONNECTED, message: errorMessage(reason) }, errorCause(reason))
}

/** 服务端响应无法按协议解析（如非法 JSON）时抛出，与网络断线区分，不自动重连。 */
export function invalidResponse(name: string, reason: unknown, status = 0): RpcError {
  return new RpcError(status, { error: INVALID_RESPONSE, message: `${name}: invalid JSON response: ${errorMessage(reason)}` }, reason)
}

/** 单值调用收到流式响应（SSE 或多条 item 帧）时的统一协议错误。 */
export function streamExpected(name: string): RpcError {
  return new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
}

export function abortReason(signal: AbortSignal, message = 'The operation was aborted.'): Error {
  const error: Error = typeof DOMException === 'function' ? new DOMException(message, 'AbortError') : Object.assign(new Error(message), { name: 'AbortError' })
  if (signal.reason !== undefined) {
    Object.defineProperty(error, 'cause', { value: signal.reason, configurable: true, enumerable: false, writable: true })
  }
  return error
}

export function isAbortError(error: unknown): boolean {
  return typeof error === 'object' && error !== null && (error as { name?: unknown }).name === 'AbortError'
}

/** 断线、握手超时和 503 `unavailable`（服务端排空或离线）都是暂时的：订阅与 query 流据此重连，mutation 由调用方排除。 */
export function isReconnectable(error: unknown): boolean {
  return isRpcError(error, DISCONNECTED) || isRpcError(error, WS_CONNECT_TIMEOUT) || isRpcError(error, 'unavailable')
}

/** 断线与订阅落后时重新调用，等待按次数翻倍并带抖动。 */
export interface Reconnect {
  baseMs: number
  maxMs: number
}

export const RECONNECT: Reconnect = { baseMs: 500, maxMs: 10_000 }

/** 第 `attempt` 次连续失败后的等待：上限翻倍，取上限的一半到全部之间的随机值，避免客户端同时重连。 */
export function reconnectDelay(policy: Reconnect, attempt: number): number {
  const ceiling = Math.min(policy.maxMs, policy.baseMs * 2 ** attempt)
  return ceiling / 2 + Math.random() * (ceiling / 2)
}

/** 等待 `ms` 或 `signal` 取消，先到者结束并移除另一方，长寿命 signal 上不留监听。 */
export function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    if (signal?.aborted) return resolve()
    const finish = () => {
      clearTimeout(timer)
      signal?.removeEventListener('abort', finish)
      resolve()
    }
    const timer = setTimeout(finish, ms)
    signal?.addEventListener('abort', finish, { once: true })
  })
}

/** 断网调用 remote procedure 时立即返回 503 unavailable（reason = "offline"），绝不隐式重放变更。 */
export function offlineError(message = 'network is offline'): RpcError {
  return new RpcError(503, {
    status: 503,
    error: 'unavailable',
    code: 'unavailable',
    message,
    details: { reason: 'offline' },
    failure: { class: 'not_executed', executed: false },
  })
}

/** 取消统一映射为 499 rpc_cancelled。 */
export function cancelledError(message = 'rpc call cancelled'): RpcError {
  return new RpcError(499, { status: 499, error: 'rpc_cancelled', code: 'rpc_cancelled', message })
}

export function isUpgradeRequired(error: unknown): error is RpcError {
  return isRpcError(error) && (error.status === 426 || error.code === 'rpc_upgrade_required')
}

export async function assertOnline(probe?: () => boolean | Promise<boolean>): Promise<void> {
  if (probe) {
    if (!(await probe())) throw offlineError()
    return
  }
  const nav = (globalThis as { navigator?: { onLine?: boolean } }).navigator
  if (nav && nav.onLine === false) throw offlineError()
}

export function mergeHeaders(base?: Record<string, string>, call?: Record<string, string>): Record<string, string> {
  const merged: Record<string, string> = {}
  for (const [k, v] of [...Object.entries(base ?? {}), ...Object.entries(call ?? {})]) {
    const lower = k.toLowerCase()
    for (const existing of Object.keys(merged)) {
      if (existing.toLowerCase() === lower) delete merged[existing]
    }
    if (lower === 'last-event-id' && v === '') continue
    merged[k] = v
  }
  return merged
}

export function headerOf(headers: Record<string, string> | undefined, target: string): string | null {
  return Object.entries(headers ?? {}).find(([name]) => name.toLowerCase() === target)?.[1] ?? null
}

export function parseApiVersion(headers: Record<string, string> | undefined, fallback?: number): number | null {
  const raw = headerOf(headers, 'x-kxed-api')
  if (raw !== null) {
    const parsed = Number(raw)
    if (Number.isInteger(parsed)) return parsed
  }
  return fallback ?? null
}

export function toRpcError(error: unknown): RpcError {
  if (error instanceof RpcError) return error
  if (error instanceof Error && error.message.trimStart().startsWith('{')) {
    try {
      const parsed = JSON.parse(error.message) as ErrorBody
      if (parsed && typeof parsed === 'object' && (parsed.status !== undefined || parsed.error || parsed.code)) {
        return toRpcError(parsed)
      }
    } catch {
      // 非 JSON 错误正文按普通异常继续映射。
    }
  }
  if (typeof error === 'object' && error !== null) {
    const record = error as Record<string, unknown>
    if (typeof record.data === 'object' && record.data !== null) {
      const data = record.data as ErrorBody
      const status = data.status ?? (typeof record.status === 'number' ? record.status : 0)
      return new RpcError(status, { ...data, status })
    }
    const status = typeof record.status === 'number' ? record.status : 0
    const body = record as ErrorBody
    if (status === 503 && body.details?.reason === 'offline') return offlineError(body.message)
    if (status === 499 || body.code === 'rpc_cancelled' || body.error === 'rpc_cancelled') return cancelledError(body.message)
    if (status > 0 || body.error || body.code || body.fields || body.violations) return new RpcError(status, body)
    return new RpcError(0, { message: error instanceof Error ? error.message : JSON.stringify(error) })
  }
  return new RpcError(0, { message: String(error) })
}

export async function notifyUpgrade(onUpgradeRequired: ((error: RpcError) => void | Promise<void>) | undefined, error: unknown): Promise<never> {
  const rpcError = toRpcError(error)
  if (isUpgradeRequired(rpcError) && onUpgradeRequired) {
    await Promise.resolve(onUpgradeRequired(rpcError)).catch(() => undefined)
  }
  throw rpcError
}

export function canonicalJson(value: unknown): string {
  if (value === null || value === undefined) return 'null'
  if (typeof value !== 'object') return JSON.stringify(value)
  if (Array.isArray(value)) return `[${value.map((item) => canonicalJson(item)).join(',')}]`
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, v]) => v !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
  return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${canonicalJson(v)}`).join(',')}}`
}

export async function* single(value: unknown): AsyncGenerator<Frame> {
  yield { kind: 'item', payload: value }
  yield { kind: 'done' }
}

export function parseStreamCursor(raw: string): { seq: number; epoch?: string } | undefined {
  const match = raw.trim().match(/^(?:([a-zA-Z0-9_-]{1,64}):)?(\d+)$/)
  return match ? { seq: Number(match[2]), epoch: match[1] } : undefined
}

export function invalidStreamCursor(seq?: number, epoch?: unknown): RpcError | undefined {
  if (seq !== undefined && (!Number.isSafeInteger(seq) || seq < 0)) return new RpcError(400, { error: 'rpc_invalid_frame', message: 'invalid stream sequence' })
  if (epoch !== undefined && (seq === undefined || typeof epoch !== 'string' || !/^[a-zA-Z0-9_-]{1,64}$/.test(epoch))) return new RpcError(400, { error: 'rpc_invalid_frame', message: 'invalid stream epoch' })
}

/** SSE 的行尾接受 <LF>、<CRLF> 与 <CR>，事件类型以 data 中的 kind 为准。 */
export async function* sseFrames(response: Response): AsyncGenerator<Frame> {
  if (!response.body) throw disconnected('the stream has no body')
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  const endings = /\r\n?|\n/g
  let pending = ''
  let skipLf = false
  let id: ReturnType<typeof parseStreamCursor>
  const data: string[] = []
  try {
    for (;;) {
      let chunk: Awaited<ReturnType<typeof reader.read>>
      try {
        chunk = await reader.read()
      } catch (error) {
        throw disconnected(error)
      }
      if (chunk.done) return
      const text = decoder.decode(chunk.value, { stream: true })
      if (!text) continue
      let start = skipLf && text.startsWith('\n') ? 1 : 0
      skipLf = text.endsWith('\r')
      endings.lastIndex = start
      let end: RegExpExecArray | null
      while ((end = endings.exec(text))) {
        const line = pending + text.slice(start, end.index)
        pending = ''
        start = endings.lastIndex
        if (line.startsWith('data:')) data.push(line.slice(5).trimStart())
        else if (line.startsWith('id:')) id = parseStreamCursor(line.slice(3))
        else if (line === '') {
          if (data.length) {
            const frame = JSON.parse(data.join('\n')) as Frame
            if (frame.kind === 'item') {
              if (id && frame.seq === undefined) frame.seq = id.seq
              if (id?.epoch && frame.seq === id.seq && frame.epoch === undefined) frame.epoch = id.epoch
              const invalid = invalidStreamCursor(frame.seq, frame.epoch)
              if (invalid) throw invalid
            }
            yield frame
            data.length = 0
          }
          id = undefined
        }
      }
      pending += text.slice(start)
    }
  } finally {
    await reader.cancel().catch(() => undefined)
  }
}

export function frameQueue() {
  const frames: Frame[] = []
  const waiting: { resolve: (frame: Frame) => void; reject: (error: unknown) => void }[] = []
  let failure: RpcError | undefined
  let closed = false
  return {
    push: (frame: Frame) => {
      if (closed) return
      const waiter = waiting.shift()
      if (waiter) waiter.resolve(frame)
      else frames.push(frame)
    },
    fail: (error: RpcError) => {
      if (closed) return
      failure = error
      closed = true
      while (waiting.length > 0) waiting.shift()!.reject(error)
    },
    close: () => {
      if (closed) return
      closed = true
      while (waiting.length > 0) waiting.shift()!.resolve({ kind: 'done' })
    },
    shift: (): Promise<Frame> => {
      const frame = frames.shift()
      if (frame) return Promise.resolve(frame)
      if (failure) return Promise.reject(failure)
      if (closed) return Promise.resolve({ kind: 'done' })
      return new Promise((resolve, reject) => waiting.push({ resolve, reject }))
    },
  }
}
