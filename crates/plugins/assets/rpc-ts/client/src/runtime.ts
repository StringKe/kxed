// kxed procedure 客户端运行时：页面里的 $kxed.rpc 由它打包，`./app rpc ts` 把它原样写进生成的 kxed-rpc.ts，没有第三方依赖。
import { isRpcError, RpcError } from './errors'
import type { ErrorBody } from './errors'

export { RpcError, isRpcError } from './errors'
export type { ErrorBody, FailureClass, Violation } from './errors'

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
