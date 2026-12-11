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

  constructor(status: number, body: ErrorBody | null | undefined) {
    super(body?.message ?? `rpc failed with ${status}`)
    this.name = 'RpcError'
    this.status = body?.status ?? status
    this.code = body?.error ?? body?.code ?? 'rpc_failed'
    this.fields = body?.fields ?? {}
    this.violations = body?.violations ?? []
    this.details = body?.details ?? {}
    this.retryAfter = body?.retry_after
    this.failure = body?.failure
  }
}

/** 不带 code 时判断是不是 RpcError，带 code 时再比对错误码。 */
export function isRpcError(error: unknown, code?: string): error is RpcError {
  return error instanceof RpcError && (code === undefined || error.code === code)
}

// procedure 的 WebSocket 传输：一条连接按 corr 多路复用调用，上行 call 与 cancel，下行沿用 item、error、done 帧。

export interface WsOptions {
  /** 每次建连时求值；有值时作为 `bearer.<token>` 子协议发出，浏览器不能设 `Authorization` 头。 */
  token?: () => string | undefined
  protocols?: string[]
  /** 浏览器 WebSocket 构造器，测试里替换。 */
  socket?: (url: string, protocols: string[]) => WebSocket
}

/** 一帧的等待队列：WebSocket 的 message 事件把帧推进来，异步迭代取走。 */
class Inbox implements AsyncIterator<Frame> {
  private frames: Frame[] = []
  private waiting: { resolve: (result: IteratorResult<Frame>) => void; reject: (error: unknown) => void }[] = []
  private failure: RpcError | undefined
  private ended = false

  constructor(private readonly onEnd?: () => void) {}

  push(frame: Frame) {
    if (this.ended) return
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
function meta(headers: Record<string, string> | undefined): Record<string, unknown> {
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

function terminalClose(event: { code: number; reason?: string }): RpcError | undefined {
  const spec = TERMINAL_CLOSE[event.code]
  if (!spec) return undefined
  return new RpcError(spec.status, {
    error: spec.error,
    message: event.reason ? `${spec.message}: ${event.reason}` : spec.message,
  })
}

/** `wsTransport('/_rpc/ws')`：连接懒建立，调用按 corr 复用；断线让在途调用以 `rpc_disconnected` 失败，下一次调用重连；终局关闭码停止重连。 */
export function wsTransport(url = '/_rpc/ws', options: WsOptions = {}): Transport {
  let ready: Promise<WebSocket> | undefined
  let terminal: RpcError | undefined
  let corr = 1
  const pending = new Map<number, Inbox>()

  const dispatch = (message: { corr?: number; kind?: string; payload?: unknown; seq?: number }) => {
    if (typeof message.corr !== 'number') return
    const inbox = pending.get(message.corr)
    if (!inbox) return
    if (message.kind === 'item') {
      inbox.push({ kind: 'item', payload: message.payload, seq: message.seq })
      return
    }
    pending.delete(message.corr)
    if (message.kind === 'done') {
      inbox.push({ kind: 'done' })
      inbox.end()
      return
    }
    inbox.push({ kind: 'error', payload: (message.payload ?? { error: 'rpc_failed', message: 'the call failed' }) as ErrorBody })
  }

  const connect = (): Promise<WebSocket> => {
    if (terminal) return Promise.reject(terminal)
    if (ready) return ready
    const token = options.token?.()
    const protocols = [...(options.protocols ?? ['kxed-rpc']), ...(token ? [`bearer.${token}`] : [])]
    const open = new Promise<WebSocket>((resolve, reject) => {
      let opened = false
      const ws = (options.socket ?? ((url, protocols) => new WebSocket(url, protocols)))(url, protocols)
      ws.onopen = () => {
        opened = true
        resolve(ws)
      }
      ws.onerror = () => {
        if (!opened) reject(disconnected('the WebSocket failed to open'))
      }
      ws.onmessage = (event) => {
        if (typeof event.data !== 'string') return
        try {
          dispatch(JSON.parse(event.data))
        } catch {
          // 解不开的帧不属于任何调用，丢掉后其它 corr 照常。
        }
      }
      ws.onclose = (event) => {
        ready = undefined
        const fatal = terminalClose(event)
        if (fatal) terminal = fatal
        const failure = fatal ?? disconnected('the WebSocket closed')
        if (!opened) reject(fatal ?? disconnected(`the WebSocket closed before opening with ${event.code}`))
        for (const [id, inbox] of pending) {
          inbox.fail(failure)
          pending.delete(id)
        }
      }
    })
    ready = open
    open.catch(() => (ready = undefined))
    return open
  }

  const start = async (name: string, input: unknown, call: CallOptions, resumeFrom?: number) => {
    if (call.signal?.aborted) throw call.signal.reason
    const ws = await connect()
    const id = corr++
    const onAbort = () => {
      if (!pending.delete(id)) return
      inbox.fail(disconnected('the call was cancelled'))
      try {
        ws.send(JSON.stringify({ corr: id, kind: 'cancel' }))
      } catch {
        // 连接已在关闭中：取消已经生效，不必再送。
      }
    }
    const inbox = new Inbox(() => call.signal?.removeEventListener('abort', onAbort))
    pending.set(id, inbox)
    call.signal?.addEventListener('abort', onAbort, { once: true })
    try {
      const frame: Record<string, unknown> = { corr: id, kind: 'call', name, ...meta(call.headers) }
      if (input !== undefined) frame.input = input
      if (typeof resumeFrom === 'number') frame.resume_from = resumeFrom
      ws.send(JSON.stringify(frame))
    } catch (error) {
      pending.delete(id)
      inbox.fail(disconnected(error))
    }
    return inbox
  }

  return {
    async call(name, input, call) {
      let value: unknown = undefined
      for await (const frame of await start(name, input, call)) {
        if (frame.kind === 'item') value = frame.payload
        else if (frame.kind === 'error') throw new RpcError(frame.payload.status ?? 0, frame.payload)
        else return value
      }
      return value
    },
    async stream(name, input, call): Promise<FrameStream> {
      const opened = await start(name, input, call)
      return {
        frames: resumable(opened, (after) => start(name, input, call, after), call.signal),
      }
    },
  }
}

/** 可靠订阅断线后带最后一个 `seq` 重订；普通流与还没见过序号的流照常把断开交给调用方。 */
async function* resumable(first: Inbox, resume: (after: number) => Promise<Inbox>, signal: AbortSignal | undefined): AsyncGenerator<Frame> {
  let inbox = first
  let lastSeq: number | undefined
  for (;;) {
    try {
      for (;;) {
        const next = await inbox.next()
        if (next.done) return
        const frame = next.value
        if (frame.kind === 'item' && typeof frame.seq === 'number') lastSeq = frame.seq
        yield frame
      }
    } catch (error) {
      if (!isRpcError(error, 'rpc_disconnected') || lastSeq === undefined || signal?.aborted) throw error
      inbox = await resume(lastSeq)
    }
  }
}

/** 优先使用 WebSocket，建连失败时回落到 HTTP；WebSocket 首次建连成功后固定使用 WebSocket，已建立的连接不受影响。 */
export function autoTransport(ws: Transport, http: Transport): Transport {
  let state: 'unknown' | 'ws' | 'http' = 'unknown'
  const run = async <T>(send: (transport: Transport) => Promise<T>): Promise<T> => {
    if (state === 'http') return send(http)
    try {
      const result = await send(ws)
      state = 'ws'
      return result
    } catch (error) {
      if (state === 'ws' || !isRpcError(error, 'rpc_disconnected')) throw error
      state = 'http'
      return send(http)
    }
  }
  return {
    call: (name, input, call) => run((transport) => transport.call(name, input, call)),
    stream: (name, input, call) => run((transport) => transport.stream(name, input, call)),
  }
}

// kxed procedure 客户端运行时：页面里的 $kxed.rpc 由它打包，`./app rpc ts` 把它原样写进生成的 kxed-rpc.ts，没有第三方依赖。


export type ProcedureKind = 'query' | 'mutation' | 'subscription'
export interface ProcedureInfo {
  kind: ProcedureKind
  stream: boolean
  idempotent?: boolean
}
export interface CallOptions {
  signal?: AbortSignal
  headers?: Record<string, string>
}
export type Frame = { kind: 'item'; payload: unknown; seq?: number } | { kind: 'error'; payload: ErrorBody } | { kind: 'done' }
/** 一次流式调用的帧；`kind` 来自响应，页面脚本没有描述时据它决定断线后是否重调；响应是一个值时另放在 `single`。 */
export interface FrameStream {
  kind?: ProcedureKind
  single?: { value: unknown }
  frames: AsyncIterator<Frame>
}

/** 协议只有一种，`fetchTransport`、`wsTransport` 与 `tauriTransport` 是它的实现。 */
export interface Transport {
  call(name: string, input: unknown, options: CallOptions): Promise<unknown>
  stream(name: string, input: unknown, options: CallOptions): Promise<FrameStream>
}

const LAGGED = 'topic_lagged'
export const DISCONNECTED = 'rpc_disconnected'

/** 连接中途断开：所有传输都用同一个码，`iterate` 据此决定重连。 */
export function disconnected(reason: unknown): RpcError {
  return new RpcError(0, { error: DISCONNECTED, message: reason instanceof Error ? reason.message : String(reason) })
}

export interface FetchOptions {
  token?: () => string | undefined
  headers?: Record<string, string>
  fetch?: typeof fetch
}

/** `POST <baseUrl>/_rpc/{name}`；带 token 时发 Bearer，否则沿用同源 cookie。 */
export function fetchTransport(baseUrl = '', options: FetchOptions = {}): Transport {
  const request = async (name: string, input: unknown, call: CallOptions): Promise<Response> => {
    const headers: Record<string, string> = { 'content-type': 'application/json' }
    for (const [k, v] of [...Object.entries(options.headers ?? {}), ...Object.entries(call.headers ?? {})]) {
      if (k.toLowerCase() === 'last-event-id') {
        for (const p of Object.keys(headers)) if (p.toLowerCase() === 'last-event-id') delete headers[p]
        if (v === '') continue
      }
      headers[k] = v
    }
    const token = options.token?.()
    if (token) headers.authorization = `Bearer ${token}`
    const send = options.fetch ?? fetch
    let response: Response
    try {
      const init: RequestInit = { method: 'POST', credentials: 'same-origin', headers, signal: call.signal }
      if (input !== undefined) init.body = JSON.stringify(input)
      response = await send(`${baseUrl}/_rpc/${name}`, init)
    } catch (error) {
      throw call.signal?.aborted ? error : disconnected(error)
    }
    if (!response.ok) throw new RpcError(response.status, await readBody(response))
    return response
  }
  const isStream = (response: Response) => (response.headers.get('content-type') ?? '').startsWith('text/event-stream')
  return {
    async call(name, input, call) {
      const response = await request(name, input, call)
      if (isStream(response)) {
        await response.body?.cancel()
        throw new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
      }
      return response.json()
    },
    async stream(name, input, call) {
      const response = await request(name, input, call)
      if (!isStream(response)) {
        const value: unknown = await response.json()
        return { single: { value }, frames: single(value) }
      }
      const kind = response.headers.get('x-kxed-kind')
      return { kind: (kind ?? undefined) as ProcedureKind | undefined, frames: sseFrames(response) }
    },
  }
}

async function readBody(response: Response): Promise<ErrorBody | null> {
  try {
    return (await response.json()) as ErrorBody
  } catch {
    return null
  }
}
async function* single(value: unknown): AsyncGenerator<Frame> {
  yield { kind: 'item', payload: value }
  yield { kind: 'done' }
}

/** SSE 的 `event` 行只用来分帧，帧的种类以 `data` 里的 `kind` 为准；读到一半断开报 `rpc_disconnected`。 */
async function* sseFrames(response: Response): AsyncGenerator<Frame> {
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
      let chunk: ReadableStreamReadResult<Uint8Array>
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

/** `@tauri-apps/api/core` 里本运行时用到的两项；缺省取 `withGlobalTauri` 放出的 `window.__TAURI__.core`。 */
export interface TauriCore {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>
  Channel: new () => { onmessage: (frame: Frame) => void }
}

/** 每消费这么多帧确认一次，与 Rust 侧 256 帧的未确认窗口配合。 */
const ACK_EVERY = 32

/** 经 `invoke("kxed_rpc")` 调用；去向、token 与身份都在 Rust 侧，取消映射到 `kxed_rpc_cancel`。 */
export function tauriTransport(core: TauriCore | undefined = (globalThis as { __TAURI__?: { core?: TauriCore } }).__TAURI__?.core): Transport {
  if (!core) throw new Error('tauriTransport needs @tauri-apps/api/core or app.withGlobalTauri')
  const tauri = core
  let next = 0
  const callId = () => `${Date.now().toString(36)}-${(next++).toString(36)}`
  /** `Idempotency-Key` 与 `X-Password-Confirmation` 在 IPC 里映射为命令参数，随本机 `Session` 或远程转发透传。 */
  const headerOf = (options: CallOptions, target: string): string | null => Object.entries(options.headers ?? {}).find(([name]) => name.toLowerCase() === target)?.[1] ?? null
  const keyOf = (options: CallOptions): string | null => headerOf(options, 'idempotency-key')
  const confirmationOf = (options: CallOptions): string | null => headerOf(options, 'x-password-confirmation')
  const bodyOf = (error: unknown): ErrorBody => (typeof error === 'object' && error !== null ? (error as ErrorBody) : { message: String(error) })
  const fail = (error: unknown) => (error instanceof RpcError ? error : new RpcError(bodyOf(error).status ?? 0, bodyOf(error)))
  return {
    async call(name, input, options) {
      const signal = options.signal
      if (signal?.aborted) throw signal.reason
      const id = callId()
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          void tauri.invoke('kxed_rpc_cancel', { callId: id })
          reject(signal?.reason)
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        tauri
          .invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: keyOf(options), confirmation: confirmationOf(options), onFrame: null })
          .then(resolve, (error) => reject(fail(error)))
          .finally(() => signal?.removeEventListener('abort', onAbort))
      })
    },
    async stream(name, input, options) {
      const id = callId()
      const channel = new tauri.Channel()
      const queue = frameQueue()
      channel.onmessage = queue.push
      options.signal?.addEventListener(
        'abort',
        () => {
          void tauri.invoke('kxed_rpc_cancel', { callId: id })
          queue.push({ kind: 'done' })
        },
        { once: true },
      )
      // invoke 只表示 IPC 本身成没成功，流的结局全部走 Channel 帧。
      tauri.invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: keyOf(options), confirmation: confirmationOf(options), onFrame: channel }).catch((error) => queue.push({ kind: 'error', payload: fail(error) as ErrorBody }))
      let consumed = 0
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (++consumed % ACK_EVERY === 0) void tauri.invoke('kxed_rpc_ack', { callId: id, n: ACK_EVERY })
          return { value: frame, done: false }
        },
      }
      return { frames }
    },
  }
}

function frameQueue() {
  const frames: Frame[] = []
  const waiting: ((frame: Frame) => void)[] = []
  return {
    push: (frame: Frame) => {
      const resolve = waiting.shift()
      if (resolve) resolve(frame)
      else frames.push(frame)
    },
    shift: (): Promise<Frame> => {
      const frame = frames.shift()
      return frame ? Promise.resolve(frame) : new Promise((resolve) => waiting.push(resolve))
    },
  }
}

/** 断线与订阅落后时重新调用，等待按次数翻倍并带抖动。 */
export interface Reconnect {
  baseMs: number
  maxMs: number
}

export interface RpcOptions {
  transport: Transport
  reconnect?: Reconnect
  /** 客户端生成时的服务端世代，作为 `X-Kxed-Api` 发出；生成的 `createRpc` 自动填写。 */
  apiVersion?: number
}

const RECONNECT: Reconnect = { baseMs: 500, maxMs: 10_000 }

const dropLastEventId = (call: CallOptions): CallOptions => (call.headers ? { ...call, headers: Object.fromEntries(Object.entries(call.headers).filter(([k]) => k.toLowerCase() !== 'last-event-id')) } : call)

/** query 流与 subscription 断线后重新调用并继续产出；mutation 流断线时报错，重调会重复副作用。 */
async function* iterate(options: RpcOptions, name: string, input: unknown, call: CallOptions, known?: ProcedureKind, first?: Promise<FrameStream>): AsyncGenerator<unknown> {
  const policy = options.reconnect ?? RECONNECT
  let attempt = 0
  let pending = first
  let kind = known
  let cursor: string | undefined
  const resetCursor = () => ((kind = 'subscription'), (cursor = ''))
  for (;;) {
    let opened: FrameStream | undefined
    try {
      const nextCall = cursor === undefined ? call : { ...call, headers: { ...dropLastEventId(call).headers, 'last-event-id': cursor } }
      const source = pending ?? options.transport.stream(name, input, nextCall)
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
          if (typeof frame.seq === 'number') cursor = String(frame.seq)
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
      if (isRpcError(error, LAGGED) && (kind === 'subscription' || kind === undefined)) resetCursor()
      else if (!isRpcError(error, DISCONNECTED) || kind === 'mutation' || kind === undefined) throw error
    } finally {
      await opened?.frames.return?.()
    }
    await sleep(delay(policy, attempt++), call.signal)
    if (call.signal?.aborted) return
  }
}
const delay = (policy: Reconnect, attempt: number): number => {
  const ceiling = Math.min(policy.maxMs, policy.baseMs * 2 ** attempt)
  return ceiling / 2 + Math.random() * (ceiling / 2)
}
const sleep = (ms: number, signal?: AbortSignal): Promise<void> =>
  new Promise((resolve) => {
    const timer = setTimeout(resolve, ms)
    signal?.addEventListener('abort', () => (clearTimeout(timer), resolve()), { once: true })
  })

/** 没有描述的一次调用立即发出：值的响应用 `await` 取，流的响应用 `for await` 读，两者共用这一次请求。 */
export type RpcCall<T = unknown> = Promise<T> & AsyncIterable<T>

function undescribed(options: RpcOptions, name: string, input: unknown, call: CallOptions): RpcCall {
  const opened = options.transport.stream(name, input, call)
  let started = false
  const value = opened.then(async (reply) => {
    if (!reply.single) {
      if (!started) await reply.frames.return?.()
      throw new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })
    }
    return reply.single.value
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

/** 筛选值：字符串、数字、布尔或字符串数组。 */
export type FilterValue = boolean | number | string | Array<string>

/** 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。 */
export type ListInput = {
  after?: string | null
  col_search?: Record<string, string>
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
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  last_page: number
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  page: number
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  per_page: number
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  total: number
} | {
  has_more: boolean
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
  limit: number
  next_cursor?: string | null
}

export type Priority = "normal" | "rush"

/** 当前身份与授权快照，供 desktop 本机执行复用；不返回 token 本身。 */
export type SessionSnapshot = {
  /** int64：超过 2^53 的值在 JS 里会丢精度 */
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

/** 带上生成时的 `API_VERSION`；服务端 `rpc.min_api_version` 高于它时调用返回 426 `rpc_upgrade_required`。 */
export function createRpc(options: RpcOptions): Rpc {
  return createRpcClient<Rpc>({ apiVersion: API_VERSION, ...options }, PROCEDURES)
}
