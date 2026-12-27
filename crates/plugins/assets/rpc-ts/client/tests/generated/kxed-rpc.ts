// 由 `./app rpc ts` 生成（api_version 4，target web），不要手改：描述变化后重新生成，`--check` 核对两者一致。
// 所有传输共用的错误载荷与客户端错误类型，与服务端 `ErrorBody` 同形；`./app rpc ts` 把它与 runtime.ts 一起写进生成物。

export interface Violation {
  field: string
  rule: string
  params: Record<string, string>
  message: string
}

export type FailureClass = 'not_executed' | 'indeterminate' | 'settled'

export interface ErrorBody {
  status?: number
  error?: string
  code?: string
  message?: string
  fields?: Record<string, string[]>
  violations?: Violation[]
  details?: Record<string, string>
  retry_after?: number
  failure?: { class: FailureClass; executed: boolean }
}

export class RpcError extends Error {
  readonly status: number
  readonly code: string
  readonly fields: Record<string, string[]>
  readonly violations: Violation[]
  readonly details: Record<string, string>
  readonly retryAfter?: number
  readonly failure?: { class: FailureClass; executed: boolean }
  readonly cause?: unknown

  constructor(status: number, body: ErrorBody | null | undefined, cause?: unknown) {
    super(body?.message ?? `rpc failed with ${status}`)
    this.name = 'RpcError'
    this.status = body?.status ?? status
    this.code = body?.error ?? body?.code ?? 'rpc_failed'
    this.fields = body?.fields ?? {}
    this.violations = body?.violations ?? []
    this.details = body?.details ?? {}
    this.retryAfter = body?.retry_after
    this.failure = body?.failure
    if (cause !== undefined) this.cause = cause
  }
}

/** 不带 code 时判断是不是 RpcError，带 code 时再比对错误码。 */
export function isRpcError(error: unknown, code?: string): error is RpcError {
  return error instanceof RpcError && (code === undefined || error.code === code)
}

// 传输层共享类型、错误规范化、离线/426 辅助与 SSE/背压帧队列。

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

// 浏览器 HTTP / SSE 传输实现。

export interface FetchOptions {
  token?: () => string | undefined
  headers?: Record<string, string>
  fetch?: typeof fetch
}

/** `POST <baseUrl>/_rpc/{name}`；带 token 时发 Bearer，否则沿用同源 cookie。 */
export function fetchTransport(baseUrl = '', options: FetchOptions = {}): Transport {
  const request = async (name: string, input: unknown, call: CallOptions): Promise<Response> => {
    const headers: Record<string, string> = { 'content-type': 'application/json', ...mergeHeaders(options.headers, call.headers) }
    const token = options.token?.()
    if (token) headers.authorization = `Bearer ${token}`
    const send = options.fetch ?? fetch
    let response: Response
    try {
      const init: RequestInit = { method: 'POST', credentials: 'same-origin', headers, signal: call.signal }
      if (input !== undefined) init.body = JSON.stringify(input)
      // 名字整体编码成一个路径段：含 `/` 或 `..` 的名字不能被浏览器归一化成另一个 procedure 的路径。
      response = await send(`${baseUrl}/_rpc/${encodeURIComponent(name)}`, init)
    } catch (error) {
      if (call.signal?.aborted) throw abortReason(call.signal)
      throw isAbortError(error) ? error : disconnected(error)
    }
    if (!response.ok) throw await readErrorResponse(name, response, call.signal)
    return response
  }
  const isStream = (response: Response) => (response.headers.get('content-type') ?? '').startsWith('text/event-stream')
  return {
    async call(name, input, call) {
      const response = await request(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel()
        throw streamExpected(name)
      }
      return readJsonResponse(name, response, call.signal)
    },
    async stream(name, input, call) {
      const response = await request(name, input, call)
      if (!isStream(response)) {
        const value: unknown = await readJsonResponse(name, response, call.signal)
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers.get('x-kxed-kind')
      return { kind: (kind ?? undefined) as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}

async function readResponseText(response: Response, signal: AbortSignal | undefined, status: number): Promise<string> {
  try {
    return await response.text()
  } catch (error) {
    if (signal?.aborted) throw abortReason(signal)
    if (isAbortError(error)) throw error
    throw disconnected(error, status)
  }
}

async function readJsonResponse(name: string, response: Response, signal?: AbortSignal): Promise<unknown> {
  const text = await readResponseText(response, signal, 0)
  if (text.trim().length === 0 && (response.status === 204 || response.status === 205)) return null
  try {
    return JSON.parse(text) as unknown
  } catch (error) {
    throw invalidResponse(name, error)
  }
}

async function readErrorResponse(name: string, response: Response, signal?: AbortSignal): Promise<RpcError> {
  const text = await readResponseText(response, signal, response.status)
  if (text.trim().length === 0) return new RpcError(response.status, null)
  let parsed: unknown
  try {
    parsed = JSON.parse(text) as unknown
  } catch (error) {
    throw invalidResponse(name, error, response.status)
  }
  const body = parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as ErrorBody) : null
  return new RpcError(response.status, body)
}

// Tauri 2 IPC 传输实现。

/** `@tauri-apps/api/core` 里本运行时用到的两项；缺省取 `withGlobalTauri` 放出的 `window.__TAURI__.core`。 */
export interface TauriCore {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>
  Channel: new () => { onmessage: (frame: Frame) => void }
}

/** 经 `invoke("kxed_rpc")` 调用；去向、token 与身份都在 Rust 侧，取消映射到 `kxed_rpc_cancel`。 */
export function tauriTransport(core: TauriCore | undefined = (globalThis as { __TAURI__?: { core?: TauriCore } }).__TAURI__?.core): Transport {
  if (!core) throw new Error('tauriTransport needs @tauri-apps/api/core or app.withGlobalTauri')
  const tauri = core
  let next = 0
  const callId = () => `${Date.now().toString(36)}-${(next++).toString(36)}`
  const fail = (error: unknown) => (error instanceof RpcError ? error : toRpcError(error))
  return {
    async call(name, input, options) {
      const signal = options.signal
      if (signal?.aborted) throw signal.reason ?? cancelledError()
      const id = callId()
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          void tauri.invoke('kxed_rpc_cancel', { callId: id })
          reject(signal?.reason ?? cancelledError())
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        tauri
          .invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: headerOf(options.headers, 'idempotency-key'), confirmation: headerOf(options.headers, 'x-password-confirmation'), onFrame: null })
          .then(resolve, (error) => reject(fail(error)))
          .finally(() => signal?.removeEventListener('abort', onAbort))
      })
    },
    async stream(name, input, options) {
      if (options.signal?.aborted) throw options.signal.reason ?? cancelledError()
      const id = callId()
      const channel = new tauri.Channel()
      const queue = frameQueue()
      channel.onmessage = queue.push
      const onAbort = () => {
        void tauri.invoke('kxed_rpc_cancel', { callId: id })
        queue.push({ kind: 'done' })
      }
      options.signal?.addEventListener('abort', onAbort, { once: true })
      // invoke 只表示 IPC 本身成没成功，流的结局全部走 Channel 帧。
      tauri.invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: headerOf(options.headers, 'idempotency-key'), confirmation: headerOf(options.headers, 'x-password-confirmation'), onFrame: channel }).catch((error) => queue.push({ kind: 'error', payload: fail(error) as ErrorBody }))
      let consumed = 0
      let finished = false
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (frame.kind === 'item' && ++consumed % ACK_EVERY === 0) {
            void tauri.invoke('kxed_rpc_ack', { callId: id, n: ACK_EVERY })
          }
          if (frame.kind === 'done' || frame.kind === 'error') {
            finished = true
            options.signal?.removeEventListener('abort', onAbort)
          }
          return { value: frame, done: false }
        },
        async return() {
          options.signal?.removeEventListener('abort', onAbort)
          queue.close()
          if (!finished) void tauri.invoke('kxed_rpc_cancel', { callId: id })
          return { value: undefined, done: true }
        },
      }
      return { frames }
    },
  }
}

// Web SSR 传输实现：服务端对接 `__kxed_ssr_call`，客户端水合期消费 `__KXED_DATA__.calls`。

export type SsrCallFn = (name: string, inputJson: string, metaJson: string) => Promise<string> | string

export interface SsrTransportOptions {
  /** 默认取全局 `__kxed_ssr_call(name, inputJson, metaJson)`。 */
  call?: SsrCallFn
  /** 脱水调用缓存表（默认优先读取 `globalThis.__KXED_DATA__?.calls`）；键格式为 `${name}:${canonicalJson(input)}`。 */
  dehydrated?: Record<string, unknown>
  /** 客户端水合命中缓存后是否消费即删（默认 true：首屏数据只用一次，之后同名同参调用走 fallback 取最新值；设为 false 时整页生命周期内重复命中）。 */
  consumeOnce?: boolean
  /** 客户端未命中脱水缓存且无 `__kxed_ssr_call` 时的兜底传输（例如 `fetchTransport()`）。 */
  fallback?: Transport
  headers?: Record<string, string>
  apiVersion?: number
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

export function ssrCacheKey(name: string, input: unknown): string {
  return `${name}:${canonicalJson(input ?? null)}`
}

/** Web SSR 传输：服务端对接 `__kxed_ssr_call` 并写入脱水缓存；客户端水合期优先命中 `__KXED_DATA__.calls`，缺失时走 fallback。 */
export function ssrTransport(options: SsrTransportOptions = {}): Transport {
  const resolveCache = (): Record<string, unknown> | undefined => options.dehydrated ?? (globalThis as { __KXED_DATA__?: { calls?: Record<string, unknown> } }).__KXED_DATA__?.calls
  const callSsr = async (name: string, input: unknown, call: CallOptions): Promise<unknown> => {
    const ssrCall = options.call ?? (globalThis as { __kxed_ssr_call?: SsrCallFn }).__kxed_ssr_call
    const cache = resolveCache()
    const key = ssrCacheKey(name, input)
    if (!ssrCall) {
      if (cache && Object.prototype.hasOwnProperty.call(cache, key)) {
        const cached = cache[key]
        if (options.consumeOnce ?? true) delete cache[key]
        return cached
      }
      if (options.fallback) {
        try {
          return await options.fallback.call(name, input, call)
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        }
      }
      throw new RpcError(500, { error: 'ssr_unavailable', code: 'ssr_unavailable', message: 'ssrTransport requires __kxed_ssr_call, dehydrated cache hit, or fallback transport' })
    }
    if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
    const headers = mergeHeaders(options.headers, call.headers)
    const meta = {
      idempotencyKey: headerOf(headers, 'idempotency-key') ?? undefined,
      confirmation: headerOf(headers, 'x-password-confirmation') ?? undefined,
      apiVersion: parseApiVersion(headers, options.apiVersion) ?? undefined,
      headers,
    }
    let raw: unknown
    try {
      raw = await ssrCall(name, canonicalJson(input ?? null), JSON.stringify(meta))
    } catch (err) {
      return notifyUpgrade(options.onUpgradeRequired, err)
    }
    const parsed: unknown = typeof raw === 'string' && raw.length > 0 ? JSON.parse(raw) : raw
    if (typeof parsed === 'object' && parsed !== null && '__kxed_error' in parsed) {
      return notifyUpgrade(options.onUpgradeRequired, (parsed as { __kxed_error: ErrorBody }).__kxed_error)
    }
    if (cache) cache[key] = parsed
    return parsed
  }

  return {
    call: (name, input, call) => callSsr(name, input, call),
    async stream(name, input, call): Promise<FrameStream> {
      const ssrCall = options.call ?? (globalThis as { __kxed_ssr_call?: SsrCallFn }).__kxed_ssr_call
      if (!ssrCall && options.fallback) {
        try {
          return await options.fallback.stream(name, input, call)
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        }
      }
      const value = await callSsr(name, input, call)
      return { single: { value }, frames: single(value) }
    },
  }
}

// Capacitor 原生 `KxedRpc` 插件传输实现。

export interface CapacitorRpcPlugin {
  call(options: Record<string, unknown>): Promise<unknown>
  startStream(options: Record<string, unknown>): Promise<{ callId?: string; kind?: ProcedureKind; single?: { value: unknown } }>
  cancelStream(options: { callId: string }): Promise<void>
  ackStream(options: { callId: string; n: number }): Promise<void>
  addListener?(eventName: 'kxedRpcFrame', listener: (event: { callId: string; frame: Frame }) => void): Promise<{ remove(): Promise<void> }>
}

export interface CapacitorTransportOptions {
  plugin?: CapacitorRpcPlugin
  transportMode?: 'http' | 'ws' | 'auto'
  apiVersion?: number
  headers?: Record<string, string>
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

/** 调用原生 `KxedRpc` Capacitor 插件，绕开移动端 WebView 跨域 Cookie 与预检限制。 */
export function capacitorTransport(options: CapacitorTransportOptions = {}): Transport {
  const cap = (globalThis as { Capacitor?: { Plugins?: { KxedRpc?: CapacitorRpcPlugin }; registerPlugin?: <T>(name: string) => T } }).Capacitor
  const plugin = options.plugin ?? cap?.Plugins?.KxedRpc ?? cap?.registerPlugin?.<CapacitorRpcPlugin>('KxedRpc')
  if (!plugin) throw new Error('capacitorTransport needs Capacitor KxedRpc plugin')
  let seq = 0
  const nextCallId = () => `cap-${Date.now().toString(36)}-${(seq++).toString(36)}`
  const inboxes = new Map<string, ReturnType<typeof frameQueue>>()
  let activeStreams = 0
  let listenerPromise: Promise<{ remove(): Promise<void> }> | undefined

  const throwIfAborted = (signal?: AbortSignal) => {
    if (signal?.aborted) throw signal.reason ?? cancelledError()
  }

  const releaseUnusedListener = async (handle?: { remove(): Promise<void> }) => {
    if (activeStreams > 0 || inboxes.size > 0) return
    listenerPromise = undefined
    await handle?.remove().catch(() => undefined)
  }

  const ensureListener = () => {
    if (!plugin.addListener) return Promise.resolve(undefined)
    if (!listenerPromise) {
      listenerPromise = plugin
        .addListener('kxedRpcFrame', (event) => {
          const inbox = inboxes.get(event.callId)
          if (!inbox) return
          if (event.frame.kind === 'error') {
            const rpcErr = toRpcError(event.frame.payload)
            if (isUpgradeRequired(rpcErr)) void Promise.resolve(options.onUpgradeRequired?.(rpcErr)).catch(() => undefined)
          }
          inbox.push(event.frame)
          if (event.frame.kind === 'done' || event.frame.kind === 'error') inboxes.delete(event.callId)
        })
        .catch((err) => {
          listenerPromise = undefined
          throw err
        })
    }
    return listenerPromise
  }

  const metaOf = (call: CallOptions) => {
    const headers = mergeHeaders(options.headers, call.headers)
    const apiVersion = parseApiVersion(headers, options.apiVersion)
    if (apiVersion !== null && headerOf(headers, 'x-kxed-api') === null) headers['x-kxed-api'] = String(apiVersion)
    return {
      headers,
      idempotencyKey: headerOf(headers, 'idempotency-key'),
      confirmation: headerOf(headers, 'x-password-confirmation'),
      apiVersion,
      lastEventId: headerOf(headers, 'last-event-id'),
    }
  }

  return {
    async call(name, input, call) {
      const signal = call.signal
      throwIfAborted(signal)
      await assertOnline(options.isOnline)
      throwIfAborted(signal)
      const callId = nextCallId()
      const meta = metaOf(call)
      return new Promise((resolve, reject) => {
        let settled = false
        const onAbort = () => {
          if (settled) return
          settled = true
          void plugin.cancelStream({ callId }).catch(() => undefined)
          reject(signal?.reason ?? cancelledError())
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        plugin
          .call({
            name,
            input: input ?? null,
            callId,
            transportMode: options.transportMode ?? 'auto',
            idempotencyKey: meta.idempotencyKey,
            confirmation: meta.confirmation,
            apiVersion: meta.apiVersion,
            headers: meta.headers,
          })
          .then(
            (res) => {
              if (settled) return
              settled = true
              if (typeof res === 'object' && res !== null && 'result' in res && 'status' in res) resolve((res as { result: unknown }).result)
              else resolve(res)
            },
            (err) => {
              if (settled) return
              settled = true
              notifyUpgrade(options.onUpgradeRequired, err).catch(reject)
            },
          )
          .finally(() => signal?.removeEventListener('abort', onAbort))
      })
    },
    async stream(name, input, call): Promise<FrameStream> {
      const signal = call.signal
      throwIfAborted(signal)
      await assertOnline(options.isOnline)
      throwIfAborted(signal)
      activeStreams += 1
      let released = false
      const releaseStream = () => {
        if (released) return
        released = true
        activeStreams = Math.max(0, activeStreams - 1)
      }
      let listenerHandle: { remove(): Promise<void> } | undefined
      try {
        listenerHandle = await ensureListener()
      } catch (err) {
        releaseStream()
        throw err
      }
      if (signal?.aborted) {
        releaseStream()
        await releaseUnusedListener(listenerHandle)
        throwIfAborted(signal)
      }
      const callId = nextCallId()
      const queue = frameQueue()
      inboxes.set(callId, queue)
      const onAbort = () => {
        inboxes.delete(callId)
        releaseStream()
        void plugin.cancelStream({ callId }).catch(() => undefined)
        queue.fail((signal?.reason instanceof RpcError ? signal.reason : undefined) ?? cancelledError())
      }
      signal?.addEventListener('abort', onAbort, { once: true })
      const meta = metaOf(call)
      let started: { kind?: ProcedureKind; single?: { value: unknown } }
      try {
        started = await plugin.startStream({
          name,
          input: input ?? null,
          callId,
          transportMode: options.transportMode ?? 'auto',
          idempotencyKey: meta.idempotencyKey,
          confirmation: meta.confirmation,
          apiVersion: meta.apiVersion,
          lastEventId: meta.lastEventId,
          headers: meta.headers,
        })
      } catch (err) {
        inboxes.delete(callId)
        releaseStream()
        signal?.removeEventListener('abort', onAbort)
        return notifyUpgrade(options.onUpgradeRequired, err)
      }
      if (started?.single) {
        inboxes.delete(callId)
        releaseStream()
        signal?.removeEventListener('abort', onAbort)
        return { kind: started.kind, single: started.single, frames: single(started.single.value) }
      }
      let consumed = 0
      let finished = false
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (frame.kind === 'item' && ++consumed % ACK_EVERY === 0) {
            void plugin.ackStream({ callId, n: ACK_EVERY }).catch(() => undefined)
          }
          if (frame.kind === 'done' || frame.kind === 'error') {
            finished = true
            inboxes.delete(callId)
            releaseStream()
            signal?.removeEventListener('abort', onAbort)
          }
          return { value: frame, done: false }
        },
        async return() {
          inboxes.delete(callId)
          releaseStream()
          signal?.removeEventListener('abort', onAbort)
          queue.close()
          if (!finished) void plugin.cancelStream({ callId }).catch(() => undefined)
          return { value: undefined, done: true }
        },
      }
      return { kind: started?.kind, frames }
    },
  }
}

// 自研 `kxed-webview` 双向异步 IPC 通道传输实现。

export interface WebviewIpcMessage {
  type: 'call' | 'stream' | 'cancel' | 'ack' | 'frame' | 'resolve' | 'reject' | 'response' | 'error'
  callId: string
  name?: string
  input?: unknown
  stream?: boolean
  idempotencyKey?: string | null
  confirmation?: string | null
  apiVersion?: number | null
  headers?: Record<string, string>
  lastEventId?: string | null
  n?: number
  frame?: Frame
  kind?: ProcedureKind
  single?: { value: unknown }
  result?: unknown
  error?: ErrorBody
}

export interface WebviewIpcBridge {
  request?: (message: WebviewIpcMessage) => Promise<unknown>
  postMessage?: (message: WebviewIpcMessage) => void
  send?: (message: WebviewIpcMessage) => void
  subscribe?: (listener: (message: WebviewIpcMessage) => void) => (() => void) | void
  addListener?: (listener: (message: WebviewIpcMessage) => void) => (() => void) | void
  onMessage?: (listener: (message: WebviewIpcMessage) => void) => (() => void) | void
  __dispatch?: (message: WebviewIpcMessage) => void
  onmessage?: ((event: { data?: unknown } | WebviewIpcMessage) => void) | null
  addEventListener?: (type: 'message', listener: (event: { data?: unknown } | WebviewIpcMessage) => void) => void
}

export interface WebviewTransportOptions {
  bridge?: WebviewIpcBridge
  headers?: Record<string, string>
  apiVersion?: number
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

function isWebviewBridge(value: WebviewIpcBridge | WebviewTransportOptions): value is WebviewIpcBridge {
  return 'postMessage' in value || 'send' in value || 'request' in value || 'subscribe' in value || 'addListener' in value || 'onMessage' in value || '__dispatch' in value || 'addEventListener' in value
}

/** 直连自研 `kxed-webview` 原生双向异步通道（`window.__kxed_ipc__`），支持流式与 256/32 背压确认。 */
export function webviewTransport(bridgeOrOptions?: WebviewIpcBridge | WebviewTransportOptions): Transport {
  const opts: WebviewTransportOptions = bridgeOrOptions ? (isWebviewBridge(bridgeOrOptions) ? { bridge: bridgeOrOptions } : bridgeOrOptions) : {}
  const bridge = opts.bridge ?? (globalThis as { __kxed_ipc__?: WebviewIpcBridge }).__kxed_ipc__
  if (!bridge) throw new Error('webviewTransport needs window.__kxed_ipc__')

  let seq = 0
  const nextCallId = () => `wv-${Date.now().toString(36)}-${(seq++).toString(36)}`
  const pendingCalls = new Map<string, { resolve: (value: unknown) => void; reject: (err: unknown) => void }>()
  const pendingStreams = new Map<string, ReturnType<typeof frameQueue>>()

  const handleInbound = (raw: unknown) => {
    const msg = (typeof raw === 'object' && raw !== null && 'data' in raw ? (raw as { data: unknown }).data : raw) as WebviewIpcMessage | undefined
    if (!msg || typeof msg !== 'object' || typeof msg.callId !== 'string') return
    if (msg.type === 'resolve' || msg.type === 'response') {
      const waiter = pendingCalls.get(msg.callId)
      if (waiter) {
        pendingCalls.delete(msg.callId)
        waiter.resolve(msg.result)
      }
      return
    }
    if (msg.type === 'reject' || msg.type === 'error') {
      const err = toRpcError(msg.error ?? msg)
      if (isUpgradeRequired(err)) void Promise.resolve(opts.onUpgradeRequired?.(err)).catch(() => undefined)
      const waiter = pendingCalls.get(msg.callId)
      if (waiter) {
        pendingCalls.delete(msg.callId)
        waiter.reject(err)
        return
      }
      const streamQueue = pendingStreams.get(msg.callId)
      if (streamQueue) {
        pendingStreams.delete(msg.callId)
        streamQueue.push({ kind: 'error', payload: err as ErrorBody })
      }
      return
    }
    if (msg.type === 'frame' && msg.frame) {
      const streamQueue = pendingStreams.get(msg.callId)
      if (!streamQueue) return
      if (msg.frame.kind === 'error') {
        const rpcErr = toRpcError(msg.frame.payload)
        if (isUpgradeRequired(rpcErr)) void Promise.resolve(opts.onUpgradeRequired?.(rpcErr)).catch(() => undefined)
      }
      streamQueue.push(msg.frame)
      if (msg.frame.kind === 'done' || msg.frame.kind === 'error') pendingStreams.delete(msg.callId)
    }
  }

  let attached = false
  const ensureAttached = () => {
    if (attached) return
    attached = true
    if (bridge.subscribe) {
      bridge.subscribe(handleInbound)
      return
    }
    if (bridge.addListener) {
      bridge.addListener(handleInbound)
      return
    }
    if (bridge.onMessage) {
      bridge.onMessage(handleInbound)
      return
    }
    if (bridge.addEventListener) {
      bridge.addEventListener('message', handleInbound)
      return
    }
    if (!Object.isFrozen(bridge)) {
      const prevDispatch = bridge.__dispatch
      bridge.__dispatch = (msg) => {
        prevDispatch?.(msg)
        handleInbound(msg)
      }
      const prevOnMessage = bridge.onmessage
      bridge.onmessage = (ev) => {
        prevOnMessage?.(ev)
        handleInbound(ev)
      }
    }
  }

  const sendMessage = (message: WebviewIpcMessage) => {
    if (bridge.postMessage) bridge.postMessage(message)
    else if (bridge.send) bridge.send(message)
    else if (bridge.request) void bridge.request(message).catch(() => undefined)
    else throw new Error('webviewTransport bridge lacks postMessage, send, or request')
  }

  const buildPayload = (type: 'call' | 'stream', callId: string, name: string, input: unknown, call: CallOptions, stream: boolean): WebviewIpcMessage => {
    const headers = mergeHeaders(opts.headers, call.headers)
    const apiVersion = parseApiVersion(headers, opts.apiVersion)
    return {
      type,
      callId,
      name,
      input: input ?? null,
      stream,
      idempotencyKey: headerOf(headers, 'idempotency-key'),
      confirmation: headerOf(headers, 'x-password-confirmation'),
      apiVersion,
      headers,
      lastEventId: stream ? headerOf(headers, 'last-event-id') : undefined,
    }
  }

  return {
    async call(name, input, call) {
      const signal = call.signal
      if (signal?.aborted) throw signal.reason ?? cancelledError()
      if (opts.isOnline) await assertOnline(opts.isOnline)
      ensureAttached()
      const callId = nextCallId()
      const payload = buildPayload('call', callId, name, input, call, false)
      if (bridge.request && !bridge.postMessage && !bridge.send) {
        return new Promise((resolve, reject) => {
          let settled = false
          const onAbort = () => {
            if (settled) return
            settled = true
            sendMessage({ type: 'cancel', callId })
            reject(signal?.reason ?? cancelledError())
          }
          signal?.addEventListener('abort', onAbort, { once: true })
          bridge.request!(payload)
            .then(
              (res) => {
                if (settled) return
                settled = true
                if (typeof res === 'object' && res !== null && 'result' in res) resolve((res as { result: unknown }).result)
                else resolve(res)
              },
              (err) => {
                if (settled) return
                settled = true
                notifyUpgrade(opts.onUpgradeRequired, err).catch(reject)
              },
            )
            .finally(() => signal?.removeEventListener('abort', onAbort))
        })
      }
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          if (!pendingCalls.delete(callId)) return
          sendMessage({ type: 'cancel', callId })
          reject(signal?.reason ?? cancelledError())
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        pendingCalls.set(callId, {
          resolve: (value) => {
            signal?.removeEventListener('abort', onAbort)
            resolve(value)
          },
          reject: (err) => {
            signal?.removeEventListener('abort', onAbort)
            notifyUpgrade(opts.onUpgradeRequired, err).catch(reject)
          },
        })
        try {
          sendMessage(payload)
        } catch (err) {
          pendingCalls.delete(callId)
          signal?.removeEventListener('abort', onAbort)
          reject(disconnected(err))
        }
      })
    },
    async stream(name, input, call): Promise<FrameStream> {
      const signal = call.signal
      if (signal?.aborted) throw signal.reason ?? cancelledError()
      if (opts.isOnline) await assertOnline(opts.isOnline)
      ensureAttached()
      const callId = nextCallId()
      const queue = frameQueue()
      pendingStreams.set(callId, queue)
      const onAbort = () => {
        pendingStreams.delete(callId)
        sendMessage({ type: 'cancel', callId })
        queue.fail((signal?.reason instanceof RpcError ? signal.reason : undefined) ?? cancelledError())
      }
      signal?.addEventListener('abort', onAbort, { once: true })

      const payload = buildPayload('call', callId, name, input, call, true)
      let started: { kind?: ProcedureKind; single?: { value: unknown } } | undefined
      if (bridge.request && !bridge.postMessage && !bridge.send) {
        try {
          started = (await bridge.request(payload)) as { kind?: ProcedureKind; single?: { value: unknown } } | undefined
        } catch (err) {
          pendingStreams.delete(callId)
          signal?.removeEventListener('abort', onAbort)
          return notifyUpgrade(opts.onUpgradeRequired, err)
        }
        if (started?.single) {
          pendingStreams.delete(callId)
          signal?.removeEventListener('abort', onAbort)
          return { kind: started.kind, single: started.single, frames: single(started.single.value) }
        }
      } else {
        try {
          sendMessage(payload)
        } catch (err) {
          pendingStreams.delete(callId)
          signal?.removeEventListener('abort', onAbort)
          throw disconnected(err)
        }
      }

      let consumed = 0
      let finished = false
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (frame.kind === 'item' && ++consumed % ACK_EVERY === 0) {
            sendMessage({ type: 'ack', callId, n: ACK_EVERY })
          }
          if (frame.kind === 'done' || frame.kind === 'error') {
            finished = true
            pendingStreams.delete(callId)
            signal?.removeEventListener('abort', onAbort)
          }
          return { value: frame, done: false }
        },
        async return() {
          pendingStreams.delete(callId)
          signal?.removeEventListener('abort', onAbort)
          queue.close()
          if (!finished) sendMessage({ type: 'cancel', callId })
          return { value: undefined, done: true }
        },
      }
      return { kind: started?.kind, frames }
    },
  }
}

// NSH QuickJS 传输实现。

export interface NshTransportOptions {
  baseUrl?: string
  endpoint?: string
  token?: () => string | undefined
  headers?: Record<string, string> | (() => Record<string, string> | Promise<Record<string, string>>)
  fetch?: typeof fetch
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

/** 适配 NSH QuickJS（原生 `fetch` + `res.text()` 兼容，无浏览器 Cookie 依赖，支持 Bearer 凭据与 426 升级回调）。 */
export function nshTransport(baseUrlOrOptions: string | NshTransportOptions = '', maybeOptions: NshTransportOptions = {}): Transport {
  const opts = typeof baseUrlOrOptions === 'string' ? { ...maybeOptions, baseUrl: baseUrlOrOptions } : baseUrlOrOptions
  const base = (opts.baseUrl ?? '').replace(/\/+$/, '')
  const endpoint = (opts.endpoint ?? '/_rpc').replace(/\/+$/, '')

  const sendRequest = async (name: string, input: unknown, call: CallOptions): Promise<Response> => {
    if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
    if (opts.isOnline) await assertOnline(opts.isOnline)
    const extra = typeof opts.headers === 'function' ? await opts.headers() : opts.headers
    const headers: Record<string, string> = { 'content-type': 'application/json', ...mergeHeaders(extra, call.headers) }
    const token = opts.token?.()
    if (token) headers.authorization = `Bearer ${token}`
    const send = opts.fetch ?? fetch
    let response: Response
    try {
      const init: RequestInit = { method: 'POST', headers, signal: call.signal }
      if (input !== undefined) init.body = JSON.stringify(input)
      // 名字整体编码成一个路径段，含 `/` 或 `..` 的名字不能落到另一个 procedure 的路径上。
      response = await send(`${base}${endpoint}/${encodeURIComponent(name)}`, init)
    } catch (error) {
      throw call.signal?.aborted ? error : disconnected(error)
    }
    if (!response.ok) {
      const errBody = await readNshBody(response)
      return notifyUpgrade(opts.onUpgradeRequired, new RpcError(response.status, errBody))
    }
    return response
  }

  const readNshJson = async (response: Response): Promise<unknown> => {
    if (typeof response.text === 'function') {
      const text = await response.text()
      return text.length > 0 ? (JSON.parse(text) as unknown) : null
    }
    return response.json()
  }

  const readNshBody = async (response: Response): Promise<ErrorBody | null> => {
    try {
      return (await readNshJson(response)) as ErrorBody
    } catch {
      return null
    }
  }

  const isStream = (response: Response) => (response.headers?.get?.('content-type') ?? '').startsWith('text/event-stream')

  return {
    async call(name, input, call) {
      const response = await sendRequest(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel?.()
        throw new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
      }
      return readNshJson(response)
    },
    async stream(name, input, call): Promise<FrameStream> {
      const response = await sendRequest(name, input, call)
      if (!isStream(response)) {
        const value = await readNshJson(response)
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers?.get?.('x-kxed-kind') ?? undefined
      return { kind: kind as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}

// 子应用与小游戏受限 `kxed_sub_rpc` 传输实现。

export interface SubAppMessagePort {
  postMessage(message: unknown): void
  addEventListener?(type: 'message', listener: (event: { data?: unknown }) => void): void
  start?(): void
}

export interface SubAppBridge {
  appId?: string
  call?: (name: string, input: unknown, options?: Record<string, unknown>) => Promise<unknown>
  stream?: (name: string, input: unknown, options?: Record<string, unknown>) => Promise<FrameStream>
  cancel?: (callId: string) => Promise<void> | void
  invoke?: (command: string, args?: Record<string, unknown>) => Promise<unknown>
  port?: SubAppMessagePort
}

export interface SubAppTransportOptions {
  appId?: string
  bridge?: SubAppBridge
  /** 沙箱 iframe 模式下必需：严格校验宿主 `event.origin`，禁止使用通配符 `*`。 */
  hostOrigin?: string
  targetWindow?: { postMessage(message: unknown, targetOrigin: string): void }
  apiVersion?: number
  headers?: Record<string, string>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

/** 子应用与小游戏受限传输：只走受限 `kxed_sub_rpc`（`window.$kxedSubApp` 或沙箱 iframe `MessageChannel`），绝不访问宿主全量 `kxed_rpc`。 */
export function subAppTransport(options: SubAppTransportOptions = {}): Transport {
  const bridge = options.bridge ?? (globalThis as { $kxedSubApp?: SubAppBridge }).$kxedSubApp
  let seq = 0
  const nextCallId = () => `sub-${Date.now().toString(36)}-${(seq++).toString(36)}`
  const pendingCalls = new Map<string, { resolve: (value: unknown) => void; reject: (err: unknown) => void }>()
  const pendingStreams = new Map<string, ReturnType<typeof frameQueue>>()
  let channelBound = false

  const handleMessage = (raw: unknown, origin?: string, source?: unknown) => {
    if (options.hostOrigin && origin !== undefined && origin !== options.hostOrigin) return
    if (options.targetWindow && source !== undefined && source !== options.targetWindow) return
    const msg = (typeof raw === 'object' && raw !== null && 'data' in raw ? (raw as { data: unknown }).data : raw) as Record<string, unknown> | undefined
    if (!msg || typeof msg !== 'object' || msg.channel !== 'kxed_sub_rpc' || typeof msg.callId !== 'string') return
    if (msg.type === 'resolve') {
      const waiter = pendingCalls.get(msg.callId)
      if (waiter) {
        pendingCalls.delete(msg.callId)
        waiter.resolve(msg.result)
      }
    } else if (msg.type === 'reject') {
      const err = toRpcError(msg.error ?? msg)
      const waiter = pendingCalls.get(msg.callId)
      if (waiter) {
        pendingCalls.delete(msg.callId)
        waiter.reject(err)
      } else {
        const streamQueue = pendingStreams.get(msg.callId)
        if (streamQueue) {
          pendingStreams.delete(msg.callId)
          streamQueue.push({ kind: 'error', payload: err as ErrorBody })
        }
      }
    } else if (msg.type === 'frame' && msg.frame) {
      const streamQueue = pendingStreams.get(msg.callId)
      if (!streamQueue) return
      const frame = msg.frame as Frame
      streamQueue.push(frame)
      if (frame.kind === 'done' || frame.kind === 'error') pendingStreams.delete(msg.callId)
    }
  }

  const bindChannel = () => {
    if (channelBound) return
    channelBound = true
    if (bridge?.port) {
      if (bridge.port.addEventListener) bridge.port.addEventListener('message', (ev) => handleMessage(ev))
      else (bridge.port as { onmessage?: ((event: { data?: unknown }) => void) | null }).onmessage = (ev) => handleMessage(ev)
      bridge.port.start?.()
      return
    }
    const win = globalThis as { addEventListener?: (type: 'message', listener: (ev: { data?: unknown; origin?: string; source?: unknown }) => void) => void }
    win.addEventListener?.('message', (ev) => handleMessage(ev, ev.origin, ev.source))
  }

  const sendSubMessage = (payload: Record<string, unknown>) => {
    if (bridge?.port) {
      bridge.port.postMessage(payload)
      return
    }
    const target = options.targetWindow ?? (globalThis as { parent?: { postMessage(msg: unknown, origin: string): void } }).parent
    if (!target || !options.hostOrigin || options.hostOrigin === '*') {
      throw new RpcError(403, { error: 'sub_app_origin_required', code: 'sub_app_origin_required', message: 'subAppTransport iframe mode requires an explicit non-wildcard hostOrigin' })
    }
    target.postMessage(payload, options.hostOrigin)
  }

  const buildMeta = (call: CallOptions) => {
    const headers = mergeHeaders(options.headers, call.headers)
    return {
      headers,
      idempotencyKey: headerOf(headers, 'idempotency-key'),
      confirmation: headerOf(headers, 'x-password-confirmation'),
      apiVersion: parseApiVersion(headers, options.apiVersion),
    }
  }

  return {
    async call(name, input, call) {
      if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
      const callId = nextCallId()
      const meta = buildMeta(call)
      if (bridge?.call) {
        const onAbort = () => void bridge.cancel?.(callId)
        call.signal?.addEventListener('abort', onAbort, { once: true })
        try {
          return await bridge.call(name, input ?? null, { ...meta, callId, signal: call.signal })
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        } finally {
          call.signal?.removeEventListener('abort', onAbort)
        }
      }
      if (bridge?.invoke) {
        const onAbort = () => void bridge.cancel?.(callId)
        call.signal?.addEventListener('abort', onAbort, { once: true })
        try {
          return await bridge.invoke('kxed_sub_rpc', { appId: options.appId ?? bridge.appId, name, input: input ?? null, callId, ...meta })
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        } finally {
          call.signal?.removeEventListener('abort', onAbort)
        }
      }
      if (!bridge?.port && !options.hostOrigin) {
        throw new RpcError(500, { error: 'sub_app_bridge_unavailable', code: 'sub_app_bridge_unavailable', message: 'subAppTransport requires window.$kxedSubApp or iframe MessageChannel/hostOrigin' })
      }
      bindChannel()
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          if (!pendingCalls.delete(callId)) return
          try {
            sendSubMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
          } catch {
            // 忽略关闭期间发送错误
          }
          reject(call.signal?.reason ?? cancelledError())
        }
        call.signal?.addEventListener('abort', onAbort, { once: true })
        pendingCalls.set(callId, {
          resolve: (value) => {
            call.signal?.removeEventListener('abort', onAbort)
            resolve(value)
          },
          reject: (err) => {
            call.signal?.removeEventListener('abort', onAbort)
            notifyUpgrade(options.onUpgradeRequired, err).catch(reject)
          },
        })
        try {
          sendSubMessage({ channel: 'kxed_sub_rpc', type: 'call', callId, name, input: input ?? null, ...meta })
        } catch (err) {
          pendingCalls.delete(callId)
          call.signal?.removeEventListener('abort', onAbort)
          reject(err)
        }
      })
    },
    async stream(name, input, call): Promise<FrameStream> {
      if (call.signal?.aborted) throw call.signal.reason ?? cancelledError()
      const meta = buildMeta(call)
      if (bridge?.stream) {
        try {
          return await bridge.stream(name, input ?? null, { ...meta, signal: call.signal })
        } catch (err) {
          return notifyUpgrade(options.onUpgradeRequired, err)
        }
      }
      if (bridge?.call || bridge?.invoke) {
        const value = await this.call(name, input, call)
        return { single: { value }, frames: single(value) }
      }
      if (!bridge?.port && !options.hostOrigin) {
        throw new RpcError(500, { error: 'sub_app_bridge_unavailable', code: 'sub_app_bridge_unavailable', message: 'subAppTransport requires window.$kxedSubApp or iframe MessageChannel/hostOrigin' })
      }
      bindChannel()
      const callId = nextCallId()
      const queue = frameQueue()
      pendingStreams.set(callId, queue)
      const onAbort = () => {
        pendingStreams.delete(callId)
        try {
          sendSubMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
        } catch {
          // 忽略关闭期间发送错误
        }
        queue.fail((call.signal?.reason instanceof RpcError ? call.signal.reason : undefined) ?? cancelledError())
      }
      call.signal?.addEventListener('abort', onAbort, { once: true })
      sendSubMessage({ channel: 'kxed_sub_rpc', type: 'stream', callId, name, input: input ?? null, ...meta })
      let finished = false
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (frame.kind === 'done' || frame.kind === 'error') {
            finished = true
            pendingStreams.delete(callId)
            call.signal?.removeEventListener('abort', onAbort)
          }
          return { value: frame, done: false }
        },
        async return() {
          pendingStreams.delete(callId)
          call.signal?.removeEventListener('abort', onAbort)
          queue.close()
          if (!finished) {
            try {
              sendSubMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
            } catch {
              // 忽略关闭期间发送错误
            }
          }
          return { value: undefined, done: true }
        },
      }
      return { frames }
    },
  }
}

// 端侧统一混合路由器：与 Rust `RpcRouter` 等价的前缀放置、冲突核对、离线 503 与 426 回调。

export type Placement = 'local' | 'remote'

export interface DescribeDocumentLike {
  procedures?: readonly { name?: string }[]
}

export interface VerifyPlacementOptions {
  localProcedures?: readonly string[] | DescribeDocumentLike
  remoteDescribe?: DescribeDocumentLike | readonly string[]
  knownProcedures?: readonly string[] | Readonly<Record<string, ProcedureInfo>>
  remoteUrl?: string
  fetch?: typeof fetch
  headers?: Record<string, string>
}

export interface HybridTransportOptions {
  local?: Transport
  remote?: Transport
  /** 与 Rust `RpcConfig::local` 等价的前缀数组或自定义判定函数。 */
  placement?: readonly string[] | ((name: string) => Placement)
  /** 本地执行前缀（与 `placement` 传数组等价）。 */
  localPrefixes?: readonly string[]
  /** `internal` procedure 名称集合，始终在本地执行。 */
  internalProcedures?: readonly string[] | ReadonlySet<string>
  localProcedures?: readonly string[] | DescribeDocumentLike
  remoteDescribe?: DescribeDocumentLike | readonly string[]
  knownProcedures?: readonly string[] | Readonly<Record<string, ProcedureInfo>>
  remoteUrl?: string
  fetch?: typeof fetch
  headers?: Record<string, string>
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
  /** 检测到 `500 rpc_placement_conflict` 时回调（用于清理登录态与本地凭据）。 */
  onPlacementConflict?: (error: RpcError) => void | Promise<void>
}

export interface HybridTransport extends Transport {
  placement(name: string): Placement
  verifyPlacement(options?: VerifyPlacementOptions): Promise<void>
}

function toNameSet(source: readonly string[] | DescribeDocumentLike | ReadonlySet<string> | Readonly<Record<string, ProcedureInfo>> | undefined): Set<string> {
  if (!source) return new Set()
  if (source instanceof Set) return new Set(source)
  if (Array.isArray(source)) return new Set(source.filter((n): n is string => typeof n === 'string'))
  if ('procedures' in source && Array.isArray((source as DescribeDocumentLike).procedures)) {
    return new Set(((source as DescribeDocumentLike).procedures ?? []).map((p) => p?.name).filter((n): n is string => typeof n === 'string'))
  }
  return new Set(Object.keys(source))
}

/** 与 Rust `RpcRouter` 等价的前缀放置、放置冲突核对（500 `rpc_placement_conflict`）、断网立即 503 与 426 升级回调。 */
export function hybridTransport(options: HybridTransportOptions): HybridTransport {
  const prefixes = Array.isArray(options.placement) ? options.placement : (options.localPrefixes ?? [])
  const internalSet = toNameSet(options.internalProcedures)

  const placement = (name: string): Placement => {
    if (!options.remote) return 'local'
    if (internalSet.has(name)) return 'local'
    if (typeof options.placement === 'function') return options.placement(name)
    return prefixes.some((prefix) => prefix.length > 0 && name.startsWith(prefix)) ? 'local' : 'remote'
  }

  const conflictError = async (problems: string[]): Promise<never> => {
    const message = problems.join('; ')
    const err = new RpcError(500, { status: 500, error: 'rpc_placement_conflict', code: 'rpc_placement_conflict', message, details: { problems: message } })
    if (options.onPlacementConflict) {
      await Promise.resolve(options.onPlacementConflict(err)).catch(() => undefined)
    }
    throw err
  }

  const verifyPlacement = async (override: VerifyPlacementOptions = {}): Promise<void> => {
    const problems: string[] = []
    for (const prefix of prefixes) {
      if (prefix.length === 0) problems.push('rpc.local prefixes must not be empty')
    }
    const localNames = toNameSet(override.localProcedures ?? options.localProcedures)
    for (const prefix of prefixes) {
      if (prefix.length > 0 && localNames.size > 0 && ![...localNames].some((name) => name.startsWith(prefix))) {
        problems.push(`rpc.local prefix \`${prefix}\` matches no registered procedure`)
      }
    }
    let remoteSource = override.remoteDescribe ?? options.remoteDescribe
    if (!remoteSource && options.remote) {
      const base = (override.remoteUrl ?? options.remoteUrl ?? '').replace(/\/+$/, '')
      const send = override.fetch ?? options.fetch ?? fetch
      const headers = mergeHeaders(options.headers, override.headers)
      const response = await send(`${base}/_rpc/_describe`, { method: 'GET', headers })
      if (!response.ok) {
        throw new RpcError(response.status, { status: response.status, error: 'rpc_describe_unavailable', message: `GET /_rpc/_describe failed with ${response.status}` })
      }
      remoteSource = (await response.json()) as DescribeDocumentLike
    }
    const remoteNames = toNameSet(remoteSource)
    if (options.remote) {
      for (const name of localNames) {
        const target = placement(name)
        if (target === 'local' && remoteNames.has(name)) {
          problems.push(`\`${name}\` runs locally under rpc.local but the remote also has it; rename one of them`)
        } else if (target === 'remote' && !remoteNames.has(name)) {
          problems.push(`\`${name}\` is registered locally, matches no rpc.local prefix, and the remote does not have it`)
        }
      }
      const knownNames = toNameSet(override.knownProcedures ?? options.knownProcedures)
      for (const name of knownNames) {
        if (!localNames.has(name) && !remoteNames.has(name)) {
          problems.push(`\`${name}\` is neither registered locally nor present on the remote`)
        }
      }
    }
    if (problems.length > 0) await conflictError(problems)
  }

  const wrapUpgradeFrames = async function* (frames: AsyncIterator<Frame>): AsyncGenerator<Frame> {
    try {
      for (;;) {
        const next = await frames.next()
        if (next.done) return
        if (next.value.kind === 'error') {
          const rpcErr = toRpcError(next.value.payload)
          if (isUpgradeRequired(rpcErr) && options.onUpgradeRequired) {
            await Promise.resolve(options.onUpgradeRequired(rpcErr)).catch(() => undefined)
          }
        }
        yield next.value
      }
    } finally {
      await frames.return?.()
    }
  }

  return {
    placement,
    verifyPlacement,
    async call(name, input, call) {
      if (placement(name) === 'local') {
        if (!options.local) throw new RpcError(500, { status: 500, error: 'rpc_local_unavailable', message: `local transport is missing for ${name}` })
        return options.local.call(name, input, call)
      }
      if (!options.remote) throw new RpcError(500, { status: 500, error: 'rpc_remote_unavailable', message: `remote transport is missing for ${name}` })
      await assertOnline(options.isOnline)
      try {
        return await options.remote.call(name, input, call)
      } catch (err) {
        return notifyUpgrade(options.onUpgradeRequired, err)
      }
    },
    async stream(name, input, call): Promise<FrameStream> {
      if (placement(name) === 'local') {
        if (!options.local) throw new RpcError(500, { status: 500, error: 'rpc_local_unavailable', message: `local transport is missing for ${name}` })
        return options.local.stream(name, input, call)
      }
      if (!options.remote) throw new RpcError(500, { status: 500, error: 'rpc_remote_unavailable', message: `remote transport is missing for ${name}` })
      await assertOnline(options.isOnline)
      let opened: FrameStream
      try {
        opened = await options.remote.stream(name, input, call)
      } catch (err) {
        return notifyUpgrade(options.onUpgradeRequired, err)
      }
      return {
        get kind() {
          return opened.kind
        },
        single: opened.single,
        unshaped: opened.unshaped,
        noAutoReconnect: opened.noAutoReconnect,
        frames: wrapUpgradeFrames(opened.frames),
      }
    },
  }
}

// WebSocket 传输共享类型、错误常量、帧元数据转换、无 seq 流策略解析与异步帧收件箱。
// 这里不声明内部类型名：生成物把全部源码拼进一个模块，模块顶层的类型名都会和用户 schema 的类型名冲突。

export const DISPOSED = 'rpc_disposed'
export const WS_FIRST_FRAME_TIMEOUT = 'rpc_ws_first_frame_timeout'
export const WS_FIRST_ITEM_TIMEOUT = 'rpc_ws_first_item_timeout'
export const WS_STREAM_CLOSED = 'rpc_ws_stream_closed'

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
  /** 本传输内每次 `stream()` 分配的订阅编号，区分同一 procedure 的多条订阅；外层 `iterate` 重新调用时是新编号。 */
  id: number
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
  /** 可选流首帧超时（毫秒）；仅取消超时订阅，不关闭共用连接上的其他订阅；订阅交付过数据后的续传不再计时。 */
  streamFirstFrameTimeoutMs?: number
  /** 可选订阅首条数据总预算（毫秒），从开始连接（握手前）计至收到首条 `item` 帧；与 `connectTimeoutMs` 可同时用；订阅交付过数据后的续传不再计时。 */
  streamFirstItemBudgetMs?: number
  /** 订阅在传输内续传或重订前的退避，默认 `{ baseMs: 500, maxMs: 10_000 }`；连续失败次数在收到数据时清零。 */
  reconnect?: Reconnect
  /** 无 `seq` 流的默认超时、`done` 与可恢复错误重订策略。 */
  unsequencedStream?: WsUnsequencedStreamPolicy
  /** 连接断开、握手超时或 `dispose()` 关闭底层连接时通知调用方。 */
  onClose?: (event: WsCloseEvent) => void
  /** 订阅生命周期与重连状态变化回调。 */
  onSubscriptionState?: (event: WsSubscriptionStateEvent) => void
}

export interface WsTransport extends Transport {
  /** 主动关闭底层 WebSocket 并终止所有在途调用，之后不再发送任何帧或重连。 */
  dispose(reason?: string): void
}

/** 一帧的等待队列：WebSocket 的 message 事件把帧推进来，异步迭代取走。用类表达式只占值名，不占类型名；实例类型写作 `InstanceType<typeof Inbox>`。 */
export const Inbox = class implements AsyncIterator<Frame> {
  frames: Frame[] = []
  waiting: { resolve: (result: IteratorResult<Frame>) => void; reject: (error: unknown) => void }[] = []
  failure: unknown = undefined
  hasFailure = false
  ended = false
  readonly onEnd?: () => void
  readonly onFrame?: (frame: Frame) => void
  /** 服务端 `open` 帧告知的调用类型；不进帧队列，首帧超时与首条数据预算不因它停表。 */
  onKind?: (kind: ProcedureKind) => void

  constructor(onEnd?: () => void, onFrame?: (frame: Frame) => void) {
    this.onEnd = onEnd
    this.onFrame = onFrame
  }

  push(frame: Frame) {
    if (this.ended) return
    this.onFrame?.(frame)
    const waiter = this.waiting.shift()
    if (waiter) waiter.resolve({ value: frame, done: false })
    else this.frames.push(frame)
  }

  /** `done` 帧之后没有更多帧；已缓存的帧仍然交出去。 */
  end() {
    this.close()
  }

  fail(error: unknown) {
    if (this.ended) return
    this.failure = error
    this.hasFailure = true
    this.close()
  }

  close() {
    if (this.ended) return
    this.ended = true
    this.onEnd?.()
    while (this.waiting.length) {
      const waiter = this.waiting.shift()!
      if (this.hasFailure) waiter.reject(this.failure)
      else waiter.resolve({ value: undefined, done: true })
    }
  }

  next(): Promise<IteratorResult<Frame>> {
    const frame = this.frames.shift()
    if (frame) return Promise.resolve({ value: frame, done: false })
    if (this.hasFailure) return Promise.reject(this.failure)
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
export function wsMeta(headers: Record<string, string> | undefined, resumeFrom?: number, resumeEpoch?: string): Record<string, unknown> {
  const frame: Record<string, unknown> = {}
  for (const [name, value] of Object.entries(headers ?? {})) {
    const header = name.toLowerCase()
    if (header === 'idempotency-key') frame.idempotency_key = value
    else if (header === 'x-password-confirmation') frame.confirmation = value
    else if (header === 'last-event-id' && resumeFrom === undefined && value) {
      const cursor = parseStreamCursor(value)
      if (!cursor || invalidStreamCursor(cursor.seq, cursor.epoch)) throw new RpcError(400, { error: 'invalid_last_event_id', message: 'invalid Last-Event-ID' })
      resumeFrom = cursor.seq
      resumeEpoch = cursor.epoch
    } else if (header === 'x-kxed-api') {
      const version = Number(value)
      if (Number.isInteger(version)) frame.api_version = version
    }
  }
  if (resumeFrom !== undefined) {
    frame.resume_from = resumeFrom
    frame.resume_epoch = resumeEpoch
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

const MAY_HAVE_BEEN_SENT = { class: 'indeterminate', executed: false } as const

export function inFlightAbortError(signal: AbortSignal): Error {
  const error = abortReason(signal, 'The operation was aborted after the request was sent; the request may have been delivered.')
  return Object.assign(error, { requestSent: true, failure: MAY_HAVE_BEEN_SENT })
}

function wsError(code: string, message: string, failure?: ErrorBody['failure']): RpcError {
  return new RpcError(0, { error: code, code, message, failure })
}

export function disposedError(reason?: string): RpcError {
  return wsError(DISPOSED, reason ? `the WebSocket transport was disposed: ${reason}` : 'the WebSocket transport was disposed')
}

/** 建连阶段的失败一定发生在任何调用帧发出之前，标成 `not_executed`；`autoTransport` 只对这类失败回落 HTTP。 */
const NOT_SENT = { class: 'not_executed', executed: false } as const

export function connectTimeoutError(ms: number): RpcError {
  return wsError(WS_CONNECT_TIMEOUT, `the WebSocket handshake timed out after ${ms}ms`, NOT_SENT)
}

export function connectFailedError(message: string): RpcError {
  return new RpcError(0, { error: DISCONNECTED, message, failure: NOT_SENT })
}

/** 只有建连失败可以换传输重发：发出之后的断连可能已经执行，mutation 不得重放。 */
export function isConnectFailure(error: unknown): boolean {
  return (isRpcError(error, DISCONNECTED) || isRpcError(error, WS_CONNECT_TIMEOUT)) && (error as RpcError).failure?.class === 'not_executed'
}

export function firstFrameTimeoutError(name: string, ms: number): RpcError {
  return wsError(WS_FIRST_FRAME_TIMEOUT, `${name}: stream first frame timed out after ${ms}ms`)
}

export function firstItemTimeoutError(name: string, ms: number): RpcError {
  return wsError(WS_FIRST_ITEM_TIMEOUT, `${name}: stream first item budget timed out after ${ms}ms`)
}

export function streamClosedError(name: string): RpcError {
  return wsError(WS_STREAM_CLOSED, `${name}: unsequenced stream closed with done`)
}

export function isWsStreamTimeoutError(error: unknown): boolean {
  return isRpcError(error, WS_FIRST_ITEM_TIMEOUT) || isRpcError(error, WS_FIRST_FRAME_TIMEOUT)
}

export function resolveUnsequencedPolicy(base?: WsUnsequencedStreamPolicy, override?: WsUnsequencedStreamPolicy) {
  const onRecoverableError = override?.onRecoverableError ?? base?.onRecoverableError
  return {
    onTimeout: override?.onTimeout ?? base?.onTimeout ?? 'error',
    onDone: override?.onDone ?? base?.onDone ?? 'complete',
    onRecoverableError: onRecoverableError ?? 'error',
    isRecoverableError: override?.isRecoverableError ?? base?.isRecoverableError,
    maxResubscribeAttempts: override?.maxResubscribeAttempts ?? base?.maxResubscribeAttempts,
    // 调用方显式指定无 seq 策略（不重订或由 wsTransport 内部接管重订）时，外层 iterate 不再越权自动重连。
    explicitNoAutoReconnect: onRecoverableError !== undefined,
  }
}

/** 无 seq 流 `onRecoverableError: 'resubscribe'` 的默认判定：在 `isReconnectable` 之外再接受 lagged 与网关类暂时错误。 */
export function isDefaultRecoverableWsError(error: RpcError): boolean {
  if (isReconnectable(error) || error.code === 'topic_lagged') return true
  if (error.status === 429 || error.status === 502 || error.status === 503 || error.status === 504) return true
  return error.failure?.class === 'not_executed' && (error.status === 408 || error.status === 429 || error.status >= 500)
}

export function normalizeErrorBody(payload: unknown): ErrorBody {
  return (payload ?? { error: 'rpc_failed', message: 'the call failed' }) as ErrorBody
}

/** 从建连前启动单次首条数据总预算计时器；到期时若仍在握手仅中断本调用，若已在途仅取消本流。 */
export function createFirstItemBudget(name: string, ms: number | undefined) {
  if (typeof ms !== 'number' || ms <= 0) return undefined
  let expired = false
  let rejectWait: ((error: RpcError) => void) | undefined
  let onInFlight: (() => void) | undefined
  const abort = new Promise<never>((_, reject) => {
    rejectWait = reject
  })
  abort.catch(() => undefined)
  let timer: ReturnType<typeof setTimeout> | undefined = setTimeout(() => {
    timer = undefined
    expired = true
    if (onInFlight) onInFlight()
    else rejectWait?.(firstItemTimeoutError(name, ms))
  }, ms)
  return {
    abort,
    isExpired: () => expired,
    bindInFlight: (handler: () => void) => {
      onInFlight = handler
    },
    clear: () => {
      if (timer !== undefined) {
        clearTimeout(timer)
        timer = undefined
      }
    },
  }
}

/** 等待共享连接握手，仅对当前调用响应 signal 取消或总预算到期，不中断共享连接上的其他调用。 */
export async function raceConnect(opening: Promise<WebSocket>, signal: AbortSignal | undefined, extraAbort?: Promise<never>): Promise<WebSocket> {
  if (!signal && !extraAbort) return opening
  const ws = await new Promise<WebSocket>((resolve, reject) => {
    let settled = false
    const settle = (fn: () => void) => {
      if (settled) return
      settled = true
      signal?.removeEventListener('abort', onAbort)
      fn()
    }
    const onAbort = () => settle(() => reject(abortReason(signal!)))
    opening.then(
      (socket) => settle(() => resolve(socket)),
      (error) => settle(() => reject(error)),
    )
    extraAbort?.catch((error) => settle(() => reject(error)))
    if (signal?.aborted) return onAbort()
    signal?.addEventListener('abort', onAbort, { once: true })
  })
  if (signal?.aborted) throw abortReason(signal)
  return ws
}

// WebSocket 订阅状态机：有 seq 可靠流带 resume_from/resume_epoch 续传，无 seq 流按显式策略处理超时、done 与可恢复错误重订；所有重订共用一套指数退避。

/** 驱动单条 WebSocket 订阅：可靠订阅带 `lastSeq` 与 `epoch` 续传，无 `seq` 流严格遵循 `policy` 且不关闭共享连接。 */
export async function* runWsSubscription(runner: {
  id: number
  name: string
  initial: { ok: true; inbox: InstanceType<typeof Inbox> } | { ok: false; error: unknown }
  /** `delivered` 为真时订阅已交付过数据，续传不再挂首帧超时与首条数据预算。 */
  openAttempt: (resumeFrom: number | undefined, resumeEpoch: string | undefined, delivered: boolean) => Promise<InstanceType<typeof Inbox>>
  signal: AbortSignal | undefined
  /** 传输已 `dispose()` 或收到终局关闭码时的错误。 */
  terminalError: () => RpcError | undefined
  policy: ReturnType<typeof resolveUnsequencedPolicy>
  reconnect: Reconnect
  onState: (event: WsSubscriptionStateEvent) => void
}): AsyncGenerator<Frame> {
  const { id, name, openAttempt, signal, terminalError, policy, onState } = runner
  let inbox: InstanceType<typeof Inbox> | undefined = runner.initial.ok ? runner.initial.inbox : undefined
  let initialError: unknown = runner.initial.ok ? undefined : runner.initial.error
  let pendingResubscribe: { reason?: RpcError } | undefined
  let lastSeq: number | undefined
  let lastEpoch: string | undefined
  let delivered = false
  let attempt = 0
  let failures = 0
  let active = false
  let closedError: RpcError | undefined

  const stopped = () => signal?.aborted || terminalError() !== undefined
  const underCap = () => !(typeof policy.maxResubscribeAttempts === 'number' && policy.maxResubscribeAttempts > 0 && attempt >= policy.maxResubscribeAttempts)
  const canResubscribeUnsequenced = (error: unknown): error is RpcError => {
    if (policy.onRecoverableError !== 'resubscribe' || !(error instanceof RpcError) || stopped()) return false
    if (isRpcError(error, DISPOSED) || isWsStreamTimeoutError(error) || !underCap()) return false
    return policy.isRecoverableError ? policy.isRecoverableError(error) : isDefaultRecoverableWsError(error)
  }
  const canResume = (error: unknown): error is RpcError => lastSeq !== undefined && error instanceof RpcError && isReconnectable(error) && !stopped()

  try {
    for (;;) {
      try {
        if (pendingResubscribe) {
          const reason = pendingResubscribe.reason
          pendingResubscribe = undefined
          active = false
          attempt += 1
          onState({ id, name, state: 'reconnecting', attempt, lastSeq, error: reason })
          await sleep(reconnectDelay(runner.reconnect, failures++), signal)
          if (signal?.aborted) return
          const fatal = terminalError()
          if (fatal) throw fatal
          inbox = await openAttempt(lastSeq, lastEpoch, delivered)
        }
        if (initialError !== undefined) {
          const pendingError = initialError
          initialError = undefined
          throw pendingError
        }
        if (!inbox) return
        for (;;) {
          const next = await inbox.next()
          if (next.done) return
          const frame = next.value
          if (frame.kind === 'item') {
            if (typeof frame.seq === 'number') {
              lastSeq = frame.seq
              lastEpoch = frame.epoch
            }
            delivered = true
            failures = 0
            if (!active) {
              active = true
              onState({ id, name, state: 'active', attempt, lastSeq })
            }
            yield frame
            continue
          }
          if (frame.kind === 'done') {
            if (lastSeq === undefined) {
              if (policy.onDone === 'error') {
                const err = streamClosedError(name)
                closedError = err
                throw err
              }
              if (policy.onDone === 'resubscribe') {
                await inbox.return()
                inbox = undefined
                if (signal?.aborted) return
                const fatal = terminalError()
                if (fatal) throw fatal
                if (!underCap()) {
                  const err = streamClosedError(name)
                  closedError = err
                  throw err
                }
                pendingResubscribe = {}
                break
              }
            }
            yield frame
            continue
          }
          const rpcError = new RpcError(frame.payload.status ?? 0, frame.payload)
          // 服务端排空时发 503 错误帧：可靠流在这里带游标续传，交给外层会丢掉游标。
          if (canResume(rpcError) || (lastSeq === undefined && canResubscribeUnsequenced(rpcError))) {
            await inbox.return()
            inbox = undefined
            pendingResubscribe = { reason: rpcError }
            break
          }
          closedError = rpcError
          yield frame
        }
      } catch (error) {
        if (lastSeq === undefined && isWsStreamTimeoutError(error) && policy.onTimeout === 'complete') {
          yield { kind: 'done' }
          return
        }
        if (canResume(error) || (lastSeq === undefined && canResubscribeUnsequenced(error))) {
          await inbox?.return()
          inbox = undefined
          pendingResubscribe = { reason: error }
          continue
        }
        if (error instanceof RpcError) closedError = error
        throw error
      }
    }
  } finally {
    await inbox?.return()
    onState({ id, name, state: 'closed', attempt, lastSeq, error: closedError })
  }
}

// procedure 的 WebSocket 传输：一条连接按 corr 多路复用调用，支持握手超时、单流首帧超时、首条数据总预算、无 seq 流显式策略与 dispose 零发送守卫。


const established = new WeakSet<Transport>()

/** `wsTransport('/_rpc/ws')`：连接懒建立，调用按 corr 复用；断线让在途调用以 `rpc_disconnected` 失败，下一次调用重连；终局关闭码或 `dispose()` 停止重连。 */
export function wsTransport(url = '/_rpc/ws', options: WsOptions = {}): WsTransport {
  let ready: Promise<WebSocket> | undefined
  let activeSocket: WebSocket | undefined
  let rejectOpening: ((error: RpcError) => void) | undefined
  let connectTimer: ReturnType<typeof setTimeout> | undefined
  let terminal: RpcError | undefined
  let disposed = false
  let corr = 1
  let subscriptionId = 0
  const pending = new Map<number, InstanceType<typeof Inbox>>()

  const clearConnectTimer = () => {
    if (connectTimer === undefined) return
    clearTimeout(connectTimer)
    connectTimer = undefined
  }

  const sendFrame = (ws: WebSocket, frame: Record<string, unknown>): boolean => {
    if (disposed || activeSocket !== ws) return false
    ws.send(JSON.stringify(frame))
    return true
  }

  const failPending = (error: RpcError) => {
    for (const [id, inbox] of pending) {
      pending.delete(id)
      inbox.fail(error)
    }
  }

  const runIsolated = (run: () => void) => {
    try {
      run()
    } catch {
      // 底层关闭和调用方回调抛错时，仍须完成连接回收和订阅状态更新。
    }
  }
  const notifyClose = (event: WsCloseEvent) => runIsolated(() => options.onClose?.(event))
  const notifySubState = (event: WsSubscriptionStateEvent) => runIsolated(() => options.onSubscriptionState?.(event))

  const dispatch = (message: { corr?: number; kind?: string; payload?: unknown; seq?: number; epoch?: unknown; procedure_kind?: unknown }) => {
    if (typeof message.corr !== 'number') return
    const inbox = pending.get(message.corr)
    if (!inbox) return
    if (message.kind === 'open') {
      const kind = message.procedure_kind
      if (kind === 'query' || kind === 'mutation' || kind === 'subscription') inbox.onKind?.(kind)
      return
    }
    if (message.kind === 'item') {
      const invalid = invalidStreamCursor(message.seq, message.epoch)
      if (invalid) return inbox.fail(invalid)
      inbox.push({ kind: 'item', payload: message.payload, seq: message.seq, ...(typeof message.epoch === 'string' ? { epoch: message.epoch } : {}) })
      return
    }
    pending.delete(message.corr)
    if (message.kind === 'done') {
      inbox.push({ kind: 'done' })
      inbox.end()
      return
    }
    inbox.push({ kind: 'error', payload: normalizeErrorBody(message.payload) })
    inbox.end()
  }

  const connect = (): Promise<WebSocket> => {
    if (terminal) return Promise.reject(terminal)
    if (ready) return ready
    const token = options.token?.()
    const protocols = [...(options.protocols ?? ['kxed-rpc']), ...(token ? [`bearer.${token}`] : [])]
    const open = new Promise<WebSocket>((resolve, reject) => {
      let opened = false
      rejectOpening = (error) => {
        if (!opened) reject(error)
      }
      let ws: WebSocket
      try {
        ws = options.socket ? options.socket(url, protocols) : new WebSocket(url, protocols)
      } catch (error) {
        rejectOpening = undefined
        reject(isRpcError(error) ? error : connectFailedError(String(error)))
        return
      }
      activeSocket = ws
      if (typeof options.connectTimeoutMs === 'number' && options.connectTimeoutMs > 0) {
        const ms = options.connectTimeoutMs
        connectTimer = setTimeout(() => {
          connectTimer = undefined
          if (opened || disposed || activeSocket !== ws) return
          activeSocket = undefined
          ready = undefined
          rejectOpening = undefined
          ws.onopen = ws.onerror = ws.onmessage = ws.onclose = null
          runIsolated(() => ws.close?.(1000, 'connect_timeout'))
          const error = connectTimeoutError(ms)
          reject(error)
          notifyClose({ code: 1000, reason: 'connect_timeout', wasClean: false, error, disposed: false })
        }, ms)
      }
      ws.onopen = () => {
        if (disposed || activeSocket !== ws) return
        opened = true
        established.add(transport)
        clearConnectTimer()
        rejectOpening = undefined
        resolve(ws)
      }
      ws.onerror = () => {
        if (disposed || activeSocket !== ws) return
        if (!opened) {
          clearConnectTimer()
          reject(connectFailedError('the WebSocket failed to open'))
        }
      }
      ws.onmessage = (event) => {
        if (disposed || activeSocket !== ws) return
        if (typeof event.data !== 'string') return
        try {
          dispatch(JSON.parse(event.data))
        } catch {
          // 解不开的帧不属于任何调用，丢掉后其它 corr 照常。
        }
      }
      ws.onclose = (event) => {
        if (disposed || activeSocket !== ws) return
        clearConnectTimer()
        activeSocket = undefined
        ready = undefined
        rejectOpening = undefined
        const fatal = terminalClose(event)
        if (fatal) terminal = fatal
        const failure = fatal ?? disconnected('the WebSocket closed')
        if (!opened) reject(fatal ?? connectFailedError(`the WebSocket closed before opening with ${event.code}`))
        failPending(failure)
        notifyClose({ code: event.code, reason: event.reason ?? '', wasClean: (event as { wasClean?: boolean }).wasClean, error: failure, disposed: false })
      }
    })
    ready = open
    open.catch(() => {
      if (ready === open) ready = undefined
    })
    return open
  }

  const start = async (name: string, input: unknown, call: CallOptions, resumeFrom?: number, resumeEpoch?: string, firstFrameTimeoutMs?: number, firstItemBudgetMs?: number, onKind?: (kind: ProcedureKind) => void) => {
    if (call.signal?.aborted) throw abortReason(call.signal)
    const budget = createFirstItemBudget(name, firstItemBudgetMs)
    let ws: WebSocket
    try {
      ws = await raceConnect(connect(), call.signal, budget?.abort)
    } catch (error) {
      budget?.clear()
      throw error
    }
    if (budget?.isExpired()) {
      budget.clear()
      throw firstItemTimeoutError(name, firstItemBudgetMs!)
    }
    if (call.signal?.aborted) {
      budget?.clear()
      throw abortReason(call.signal)
    }
    if (disposed || activeSocket !== ws) {
      budget?.clear()
      throw terminal ?? disconnected('the WebSocket closed')
    }
    const id = corr++
    let firstFrameTimer: ReturnType<typeof setTimeout> | undefined
    const clearFirstFrameTimer = () => {
      if (firstFrameTimer === undefined) return
      clearTimeout(firstFrameTimer)
      firstFrameTimer = undefined
    }
    const sendCancel = () => {
      try {
        sendFrame(ws, { corr: id, kind: 'cancel' })
      } catch {
        // 连接已关闭时忽略单流取消帧。
      }
    }
    const cancelInFlight = (error: unknown) => {
      if (!pending.delete(id)) return
      clearFirstFrameTimer()
      budget?.clear()
      inbox.fail(error)
      sendCancel()
    }
    const onAbort = () => cancelInFlight(inFlightAbortError(call.signal!))
    const inbox = new Inbox(
      () => {
        clearFirstFrameTimer()
        budget?.clear()
        call.signal?.removeEventListener('abort', onAbort)
        // 登记还在说明调用方提前结束（break 或 return）：删登记并让服务端停止推送。
        if (pending.delete(id)) sendCancel()
      },
      (frame) => {
        clearFirstFrameTimer()
        if (frame.kind === 'item' || frame.kind === 'done' || frame.kind === 'error') {
          budget?.clear()
        }
      },
    )
    inbox.onKind = onKind
    budget?.bindInFlight(() => cancelInFlight(firstItemTimeoutError(name, firstItemBudgetMs!)))
    pending.set(id, inbox)
    call.signal?.addEventListener('abort', onAbort, { once: true })
    try {
      const frame: Record<string, unknown> = { corr: id, kind: 'call', name, ...wsMeta(call.headers, resumeFrom, resumeEpoch) }
      if (onKind) frame.ack_open = true
      if (input !== undefined) frame.input = input
      if (!sendFrame(ws, frame)) {
        pending.delete(id)
        budget?.clear()
        inbox.fail(terminal ?? disconnected('the WebSocket closed'))
        return inbox
      }
      if (typeof firstFrameTimeoutMs === 'number' && firstFrameTimeoutMs > 0) {
        firstFrameTimer = setTimeout(() => {
          firstFrameTimer = undefined
          cancelInFlight(firstFrameTimeoutError(name, firstFrameTimeoutMs))
        }, firstFrameTimeoutMs)
      }
    } catch (error) {
      pending.delete(id)
      budget?.clear()
      inbox.fail(isRpcError(error) ? error : disconnected(error))
    }
    return inbox
  }

  const transport: WsTransport = {
    async call(name, input, call) {
      let value: unknown = undefined
      let items = 0
      for await (const frame of await start(name, input, call)) {
        if (frame.kind === 'item') {
          if (++items > 1) throw streamExpected(name)
          value = frame.payload
        } else if (frame.kind === 'error') {
          throw new RpcError(frame.payload.status ?? 0, frame.payload)
        } else {
          return value
        }
      }
      throw disconnected(`${name}: the stream ended before done`)
    },
    async stream(name, input, call): Promise<FrameStream> {
      const firstFrameMs = options.streamFirstFrameTimeoutMs
      const firstItemBudgetMs = call.firstItemBudgetMs ?? options.streamFirstItemBudgetMs
      const policy = resolveUnsequencedPolicy(options.unsequencedStream, call.unsequenced)
      // WebSocket 帧不带调用类型：服务端在流开始推送前用 `open` 帧告知，没有过程描述的调用据它决定断线后能否重订。
      let kind: ProcedureKind | undefined
      const learnKind = (value: ProcedureKind) => void (kind ??= value)
      // 两个期限只管「订阅发出后多久见到数据」：交付过数据的订阅续传时不再计时，安静的订阅断线恢复后不会被判超时。
      const openAttempt = (resumeFrom: number | undefined, resumeEpoch: string | undefined, delivered: boolean) => start(name, input, call, resumeFrom, resumeEpoch, delivered ? undefined : firstFrameMs, delivered ? undefined : firstItemBudgetMs, learnKind)
      const id = ++subscriptionId
      notifySubState({ id, name, state: 'subscribing', attempt: 0 })
      let initial: { ok: true; inbox: InstanceType<typeof Inbox> } | { ok: false; error: unknown }
      try {
        initial = { ok: true, inbox: await openAttempt(undefined, undefined, false) }
      } catch (error) {
        // 首次失败一律抛给调用方，`autoTransport` 才能据此回落 HTTP，外层 `iterate` 才能按退避重连。
        if (!(isWsStreamTimeoutError(error) && policy.onTimeout === 'complete')) {
          notifySubState({ id, name, state: 'closed', attempt: 0, error: error instanceof RpcError ? error : undefined })
          throw error
        }
        initial = { ok: false, error }
      }
      return {
        unshaped: true,
        get kind() {
          return kind
        },
        noAutoReconnect: policy.explicitNoAutoReconnect || undefined,
        frames: runWsSubscription({
          id,
          name,
          initial,
          openAttempt,
          signal: call.signal,
          terminalError: () => terminal,
          policy,
          reconnect: options.reconnect ?? RECONNECT,
          onState: notifySubState,
        }),
      }
    },
    dispose(reason?: string) {
      if (disposed) return
      disposed = true
      clearConnectTimer()
      const error = disposedError(reason)
      terminal = error
      ready = undefined
      const rejectPendingOpen = rejectOpening
      rejectOpening = undefined
      const socket = activeSocket
      activeSocket = undefined
      if (socket) socket.onopen = socket.onerror = socket.onmessage = socket.onclose = null
      rejectPendingOpen?.(error)
      failPending(error)
      if (!socket) return
      const closeReason = reason ?? 'disposed'
      runIsolated(() => socket.close?.(1000, closeReason))
      notifyClose({ code: 1000, reason: closeReason, wasClean: true, error, disposed: true })
    },
  }
  return transport
}

/** 优先使用 WebSocket，建连失败或握手超时时回落到 HTTP；WebSocket 首次建连成功后固定使用 WebSocket，已建立的连接不受影响。调用帧发出后的断连原样抛出，不改走 HTTP 重发。 */
export function autoTransport(ws: Transport, http: Transport): Transport {
  let state: 'unknown' | 'ws' | 'http' = 'unknown'
  const run = async <T>(send: (transport: Transport) => Promise<T>): Promise<T> => {
    if (state === 'http') return send(http)
    try {
      const result = await send(ws)
      state = 'ws'
      return result
    } catch (error) {
      if (state === 'ws' || established.has(ws) || !isConnectFailure(error)) throw error
      state = 'http'
      return send(http)
    }
  }
  return {
    call: (name, input, call) => run((transport) => transport.call(name, input, call)),
    stream: (name, input, call) => run((transport) => transport.stream(name, input, call)),
  }
}

// kxed procedure 客户端运行时核心：`createRpcClient`、重连迭代与全端传输再导出。


const LAGGED = 'topic_lagged'

export interface RpcOptions {
  transport: Transport
  reconnect?: Reconnect
  /** 客户端生成时的服务端世代，作为 `X-Kxed-Api` 发出；生成的 `createRpc` 自动填写。 */
  apiVersion?: number
}

const dropLastEventId = (call: CallOptions): CallOptions => (call.headers ? { ...call, headers: Object.fromEntries(Object.entries(call.headers).filter(([k]) => k.toLowerCase() !== 'last-event-id')) } : call)

const resumable = (kind: ProcedureKind | undefined) => kind === 'query' || kind === 'subscription'

/** mutation 与不知道 kind 的调用（可能是 mutation）不许传输层按无 seq 策略重订、把超时当正常结束：重调会重复副作用，提前结束会掩盖执行了一半。 */
const guardedCall = (call: CallOptions, kind: ProcedureKind | undefined): CallOptions => (resumable(kind) ? call : { ...call, unsequenced: { ...call.unsequenced, onDone: 'complete', onRecoverableError: 'error', onTimeout: 'error' } })

/** query 流与 subscription 断线、超时或服务端 503 排空后按退避重新调用并继续产出；mutation 流报错，重调会重复副作用。 */
async function* iterate(options: RpcOptions, name: string, input: unknown, call: CallOptions, known?: ProcedureKind, first?: Promise<FrameStream>): AsyncGenerator<unknown> {
  const policy = options.reconnect ?? RECONNECT
  let attempt = 0
  let pending = first
  let kind = known
  let cursor: string | undefined
  const resetCursor = () => ((kind = 'subscription'), (cursor = ''))
  for (;;) {
    let opened: FrameStream | undefined
    // 类型未知时这次打开带着 guardedCall 加的策略，传输因此报告的 noAutoReconnect 不是调用方的选择；能否重连按服务端随后告知的类型决定。
    const guarded = !resumable(kind)
    try {
      const nextCall = cursor === undefined ? call : { ...call, headers: { ...dropLastEventId(call).headers, 'last-event-id': cursor } }
      const source = pending ?? options.transport.stream(name, input, guardedCall(nextCall, kind))
      pending = undefined
      opened = await source
      kind ??= opened.kind
      for (;;) {
        const next = await opened.frames.next()
        if (call.signal?.aborted) return
        if (next.done) throw disconnected(`${name}: the stream ended before done`)
        const frame = next.value
        if (frame.kind === 'done') return
        if (frame.kind === 'item') {
          attempt = 0
          kind ??= opened.kind
          if (kind === 'mutation' && frame.seq !== undefined) throw new RpcError(400, { error: 'rpc_invalid_frame', message: 'a mutation stream cannot carry a resume cursor' })
          if (typeof frame.seq === 'number') cursor = frame.epoch ? `${frame.epoch}:${frame.seq}` : String(frame.seq)
          yield frame.payload
          continue
        }
        if ((frame.payload.error === LAGGED || frame.payload.code === LAGGED) && (kind === 'subscription' || kind === undefined)) {
          resetCursor()
          break
        }
        throw frame.payload instanceof RpcError ? frame.payload : new RpcError(frame.payload.status ?? 0, frame.payload)
      }
    } catch (error) {
      if (call.signal?.aborted) return
      // WebSocket 在流打开之后才由服务端告知类型，断线时再取一次。
      kind ??= opened?.kind
      if (opened?.noAutoReconnect && !guarded) throw error
      if (isRpcError(error, LAGGED) && (kind === 'subscription' || kind === undefined)) resetCursor()
      else if (!isReconnectable(error) || kind === 'mutation' || kind === undefined) throw error
    } finally {
      await opened?.frames.return?.()
    }
    await sleep(reconnectDelay(policy, attempt++), call.signal)
    if (call.signal?.aborted) return
  }
}

/** 响应形状未知时按帧取值：一条 `item` 后接 `done` 是值，`done` 前出现第二条 `item` 是流。 */
async function unaryValue(name: string, frames: AsyncIterator<Frame>): Promise<unknown> {
  let value: unknown = undefined
  let items = 0
  try {
    for (;;) {
      const next = await frames.next()
      if (next.done) throw disconnected(`${name}: the stream ended before done`)
      const frame = next.value
      if (frame.kind === 'done') return value
      if (frame.kind === 'error') throw new RpcError(frame.payload.status ?? 0, frame.payload)
      if (++items > 1) throw streamExpected(name)
      value = frame.payload
    }
  } finally {
    await frames.return?.()
  }
}

/** 没有描述的一次调用立即发出：值的响应用 `await` 取，流的响应用 `for await` 读，两者共用这一次请求。 */
export type RpcCall<T = unknown> = Promise<T> & AsyncIterable<T>

function undescribed(options: RpcOptions, name: string, input: unknown, call: CallOptions): RpcCall {
  const opened = options.transport.stream(name, input, guardedCall(call, undefined))
  let started = false
  const value = opened.then(async (reply) => {
    if (reply.single) return reply.single.value
    if (reply.unshaped && !started) return unaryValue(name, reply.frames)
    if (!started) await reply.frames.return?.()
    throw streamExpected(name)
  })
  // 只被 for await 读的流不会有人 await 这个值，它的拒绝不能变成未处理的 rejection。
  value.catch(() => undefined)
  return Object.assign(value, {
    [Symbol.asyncIterator]: () => {
      const reuse = started ? undefined : opened
      started = true
      return iterate(options, name, input, call, undefined, reuse)
    },
  })
}

/** `rpc.orders.create(input)` 发出 `orders.create`，`rpc.createOrder(input)` 发出 `create_order`。 */
export function procedureName(path: readonly string[]): string {
  return path.map((segment) => segment.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`)).join('.')
}

/** 按属性路径拼出 procedure 名的客户端；`procedures` 是生成代码给出的 kind 与 stream，页面脚本里为空。生成的 kxed-rpc.ts 用带类型的 `createRpc` 包住它。 */
export function createRpcClient<T = Record<string, unknown>>(options: RpcOptions, procedures: Readonly<Record<string, ProcedureInfo>> = {}): T {
  const invoke = (path: string[], input: unknown, given: CallOptions = {}): unknown => {
    const call = options.apiVersion === undefined ? given : { ...given, headers: { 'x-kxed-api': String(options.apiVersion), ...given.headers } }
    const name = procedureName(path)
    const info = procedures[name]
    const stream = () => iterate(options, name, input, call, info?.kind)
    if (info?.stream) return { [Symbol.asyncIterator]: stream }
    if (info) return options.transport.call(name, input, call)
    return undescribed(options, name, input, call)
  }
  const node = (path: string[]): unknown =>
    new Proxy(() => undefined, {
      get: (_, property) => (typeof property === 'string' && property !== 'then' ? node([...path, property]) : undefined),
      apply: (_, __, args: unknown[]) => invoke(path, args[0], args[1] as CallOptions | undefined),
    })
  return node([]) as T
}

export const API_VERSION = 4

export type Change = {
  order: orders_Order
}

export type CreateOrder = {
  priority?: Priority | null
  qty: number
  sku: string
}

export type Feed = {
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  shop_id: number
}

/** 多条筛选规则之间的逻辑组合方式。 */
export type FilterMatch = "all" | "any"

/** 结构化筛选条件支持的比较与匹配操作符。 */
export type FilterOp = "eq" | "ne" | "in" | "not_in" | "gt" | "gte" | "lt" | "lte" | "between" | "prefix" | "contains" | "is_null" | "is_not_null"

/** 单条结构化高级筛选规则：列名、操作符与至多两个操作数。 */
export type FilterRule = {
  field: string
  op: FilterOp
  value?: FilterValue | null
  value_to?: FilterValue | null
}

/** 筛选值：字符串、数字、布尔或字符串数组。 */
export type FilterValue = boolean | number | string | Array<string>

/** 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。 */
export type ListInput = {
  after?: string | null
  col_search?: Record<string, string>
  filter_match?: FilterMatch
  filter_rules?: Array<FilterRule>
  filters?: Record<string, FilterValue>
  group?: string | null
  page?: number | null
  parent?: string | null
  per_page?: number | null
  search?: string | null
  sort?: Array<SortKey>
  trashed?: boolean
}

export type Note = {
  text: string
}

/** 翻页链接是带查询参数的绝对路径（不含协议与主机），没有对应页时是 `null`。 */
export type PageLinks = {
  first?: string | null
  last?: string | null
  next?: string | null
  prev?: string | null
}

/** 页码分页给总数与最后一页；游标分页不数总数，只给下一页游标与是否还有。 */
export type PageMeta = {
  last_page: number
  page: number
  per_page: number
  total: number
} | {
  has_more: boolean
  limit: number
  next_cursor?: string | null
}

export type Priority = "normal" | "rush"

/** 当前身份与授权快照，供 desktop 本机执行复用；不返回 token 本身。 */
export type SessionSnapshot = {
  expires_at_unix_secs?: number | null
  guard: string
  permissions: Array<string>
  roles: Array<string>
  subject: string
  tenant?: string | null
}

/** 列表查询的排序方向。 */
export type SortDirection = "asc" | "desc"

/** 单个列表排序键：列名与排序方向。 */
export type SortKey = {
  column: string
  direction?: SortDirection
}

export type Status = {
  status: "pending"
} | {
  carrier: string
  status: "shipped"
}

export type UploadBegin = {
  name: string
  /** 字节数；上界是 JS 能精确表示的 2^53 - 1，浏览器与 TS 客户端都能原样传。 */
  size: number
}

/** `upload.begin` 签发的上传地址与令牌。 */
export type UploadTicket = {
  token: string
  url: string
}

export type billing_Order = {
  amount: number
  invoice: string
}

/** 订单。 */
export type orders_Order = {
  /**
   * 订单号。
   * int64：超过 2^53 的值在 JS 里会丢精度
   */
  id: number
  note?: Note | null
  sku: string
  status: Status
  title?: string | null
}

export interface Rpc {
  createOrder(input: CreateOrder, options?: CallOptions): Promise<billing_Order>
  orders: {
    /** 创建订单。 */
    create(input: CreateOrder, options?: CallOptions): Promise<orders_Order>
    feed(input: Feed, options?: CallOptions): AsyncIterable<Change>
    /** 按订单号取订单。 */
    get(input: {
      /** int64：超过 2^53 的值在 JS 里会丢精度 */
      id: number
    }, options?: CallOptions): Promise<orders_Order>
    list(input?: null, options?: CallOptions): Promise<{
      data: Array<orders_Order>
      links: PageLinks
      meta: PageMeta
    }>
    /** 改订单标题，订单号与表单字段在同一个对象里。 */
    retitle(input: {
      /** int64：超过 2^53 的值在 JS 里会丢精度 */
      id: number
    } & ({
      priority?: Priority | null
      title: string
    }), options?: CallOptions): Promise<null>
    /** 按搜索词、筛选与排序列订单。 */
    search(input: ListInput, options?: CallOptions): Promise<{
      data: Array<orders_Order>
      links: PageLinks
      meta: PageMeta
    }>
  }
  session: {
    /** 当前身份、租户与令牌能力快照（不再依赖旧 `Grants` 静态快照）。 */
    current(input?: null, options?: CallOptions): Promise<SessionSnapshot>
  }
  upload: {
    /** 签发上传地址与令牌；令牌再作为 `UploadRef` 写进别的 procedure 的 input。 */
    begin(input: UploadBegin, options?: CallOptions): Promise<UploadTicket>
  }
}

export const PROCEDURES: Readonly<Record<string, ProcedureInfo>> = {
  "create_order": { kind: 'mutation', stream: false, idempotent: false },
  "orders.create": { kind: 'mutation', stream: false, idempotent: false },
  "orders.feed": { kind: 'subscription', stream: true, idempotent: true },
  "orders.get": { kind: 'query', stream: false, idempotent: true },
  "orders.list": { kind: 'query', stream: false, idempotent: true },
  "orders.retitle": { kind: 'mutation', stream: false, idempotent: false },
  "orders.search": { kind: 'query', stream: false, idempotent: true },
  "session.current": { kind: 'query', stream: false, idempotent: true },
  "upload.begin": { kind: 'mutation', stream: false, idempotent: false },
}

export type CreateRpcOptions = Omit<RpcOptions, 'transport'> & { transport?: Transport }

/** 带上生成时的 `API_VERSION`；服务端 `rpc.min_api_version` 高于它时调用返回 426 `rpc_upgrade_required`。 */
export function createRpc(options: CreateRpcOptions = {}): Rpc {
  const transport = options.transport ?? (typeof (globalThis as { __kxed_ssr_call?: unknown }).__kxed_ssr_call === 'function' ? ssrTransport() : fetchTransport())
  return createRpcClient<Rpc>({ apiVersion: API_VERSION, ...options, transport }, PROCEDURES)
}
