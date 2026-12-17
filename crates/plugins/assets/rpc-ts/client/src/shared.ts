// 传输层共享类型、错误规范化、离线/426 辅助与 SSE/背压帧队列。
import { isRpcError, RpcError } from './errors'
import type { ErrorBody } from './errors'

export type ProcedureKind = 'query' | 'mutation' | 'subscription'
export interface ProcedureInfo {
  kind: ProcedureKind
  stream: boolean
  idempotent?: boolean
}
/** 无 `seq` 流在首条数据总预算超时后的结束方式。 */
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
  resubscribeDelayMs?: number | ((attempt: number) => number)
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
export type Frame = { kind: 'item'; payload: unknown; seq?: number } | { kind: 'error'; payload: ErrorBody } | { kind: 'done' }
/** 一次流式调用的帧；`kind` 来自响应，页面脚本没有描述时据它决定断线后是否重调；响应是一个值时另放在 `single`。 */
export interface FrameStream {
  kind?: ProcedureKind
  single?: { value: unknown }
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
/** 每消费这么多帧确认一次，与 Rust 侧 256 帧的未确认窗口配合。 */
export const ACK_EVERY = 32

/** 连接中途断开：所有传输都用同一个码，`iterate` 据此决定重连。 */
export function disconnected(reason: unknown): RpcError {
  return new RpcError(0, { error: DISCONNECTED, message: reason instanceof Error ? reason.message : String(reason) })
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

/** SSE 的 `event` 行只用来分帧，帧的种类以 `data` 里的 `kind` 为准；读到一半断开报 `rpc_disconnected`。 */
export async function* sseFrames(response: Response): AsyncGenerator<Frame> {
  if (!response.body) throw disconnected('the stream has no body')
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  try {
    for (;;) {
      let split = buffer.indexOf('\n\n')
      while (split >= 0) {
        let id: number | undefined
        const dataLines: string[] = []
        for (const raw of buffer.slice(0, split).split('\n')) {
          const line = raw.replace(/\r$/, '')
          if (line.startsWith('data:')) dataLines.push(line.slice(5).trimStart())
          else if (line.startsWith('id:')) {
            const parsed = Number(line.slice(3).trimStart())
            if (Number.isSafeInteger(parsed) && parsed >= 0) id = parsed
          }
        }
        buffer = buffer.slice(split + 2)
        if (dataLines.length > 0) {
          const frame = JSON.parse(dataLines.join('\n')) as Frame
          if (frame.kind === 'item' && frame.seq === undefined && id !== undefined) frame.seq = id
          yield frame
        }
        split = buffer.indexOf('\n\n')
      }
      let chunk: Awaited<ReturnType<typeof reader.read>>
      try {
        chunk = await reader.read()
      } catch (error) {
        throw disconnected(error)
      }
      if (chunk.done) return
      buffer += decoder.decode(chunk.value, { stream: true })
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
