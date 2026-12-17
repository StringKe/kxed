// procedure 的 WebSocket 传输：一条连接按 corr 多路复用调用，上行 call 与 cancel，下行沿用 item、error、done 帧。
import { isRpcError, RpcError } from './errors'
import type { ErrorBody } from './errors'
import { disconnected } from './runtime'
import type { CallOptions, Frame, FrameStream, Transport } from './runtime'

export const DISPOSED = 'rpc_disposed'

export interface WsCloseEvent {
  code: number
  reason: string
  wasClean?: boolean
  /** 连接关闭、终局错误或 `dispose()` 对应的规范化错误。 */
  error: RpcError
  /** 是否由调用方主动调用 `dispose()` 触发。 */
  disposed: boolean
}

export interface WsOptions {
  /** 每次建连时求值；有值时作为 `bearer.<token>` 子协议发出，浏览器不能设 `Authorization` 头。 */
  token?: () => string | undefined
  protocols?: string[]
  /** 浏览器 WebSocket 构造器，测试里替换。 */
  socket?: (url: string, protocols: string[]) => WebSocket
  /** 连接断开或 `dispose()` 关闭底层连接时通知调用方。 */
  onClose?: (event: WsCloseEvent) => void
}

export interface WsTransport extends Transport {
  /** 主动关闭底层 WebSocket 并终止所有在途调用，之后不再重连。 */
  dispose(reason?: string): void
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
  return new RpcError(spec.status, { error: spec.error, message: event.reason ? `${spec.message}: ${event.reason}` : spec.message })
}

function abortReason(signal: AbortSignal): unknown {
  if (signal.reason !== undefined) return signal.reason
  if (typeof DOMException === 'function') return new DOMException('The operation was aborted.', 'AbortError')
  return Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' })
}

function disposedError(reason?: string): RpcError {
  return new RpcError(0, { error: DISPOSED, code: DISPOSED, message: reason ? `the WebSocket transport was disposed: ${reason}` : 'the WebSocket transport was disposed' })
}

/** `wsTransport('/_rpc/ws')`：连接懒建立，调用按 corr 复用；断线让在途调用以 `rpc_disconnected` 失败，下一次调用重连；终局关闭码或 `dispose()` 停止重连。 */
export function wsTransport(url = '/_rpc/ws', options: WsOptions = {}): WsTransport {
  let ready: Promise<WebSocket> | undefined
  let activeSocket: WebSocket | undefined
  let rejectOpening: ((error: RpcError) => void) | undefined
  let terminal: RpcError | undefined
  let disposed = false
  let corr = 1
  const pending = new Map<number, Inbox>()

  const failPending = (error: RpcError) => {
    for (const [id, inbox] of pending) {
      inbox.fail(error)
      pending.delete(id)
    }
  }

  const notifyClose = (event: WsCloseEvent) => {
    try {
      options.onClose?.(event)
    } catch {
      // 调用方回调异常不影响传输层状态回收。
    }
  }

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
      rejectOpening = (error) => {
        if (!opened) reject(error)
      }
      const ws = (options.socket ?? ((url, protocols) => new WebSocket(url, protocols)))(url, protocols)
      activeSocket = ws
      ws.onopen = () => {
        if (disposed || activeSocket !== ws) return
        opened = true
        rejectOpening = undefined
        resolve(ws)
      }
      ws.onerror = () => {
        if (disposed || activeSocket !== ws) return
        if (!opened) reject(disconnected('the WebSocket failed to open'))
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
        activeSocket = undefined
        ready = undefined
        rejectOpening = undefined
        const fatal = terminalClose(event)
        if (fatal) terminal = fatal
        const failure = fatal ?? disconnected('the WebSocket closed')
        if (!opened) reject(fatal ?? disconnected(`the WebSocket closed before opening with ${event.code}`))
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

  const waitForConnect = async (signal: AbortSignal | undefined): Promise<WebSocket> => {
    if (signal?.aborted) throw abortReason(signal)
    const opening = connect()
    if (!signal) return opening
    // 仅提前结束已取消的调用，不中断共享同一条握手连接的其他并发调用。
    const ws = await new Promise<WebSocket>((resolve, reject) => {
      const onAbort = () => reject(abortReason(signal))
      if (signal.aborted) return onAbort()
      signal.addEventListener('abort', onAbort, { once: true })
      opening.then(
        (socket) => (signal.removeEventListener('abort', onAbort), resolve(socket)),
        (error) => (signal.removeEventListener('abort', onAbort), reject(error)),
      )
    })
    if (signal.aborted) throw abortReason(signal)
    return ws
  }

  const start = async (name: string, input: unknown, call: CallOptions, resumeFrom?: number) => {
    const ws = await waitForConnect(call.signal)
    if (call.signal?.aborted) throw abortReason(call.signal)
    if (disposed) throw terminal ?? disposedError()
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
    dispose(reason?: string) {
      if (disposed) return
      disposed = true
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
      try {
        socket.close?.(1000, closeReason)
      } catch {
        // 底层已关闭或测试桩未实现 close 时忽略。
      }
      notifyClose({ code: 1000, reason: closeReason, wasClean: true, error, disposed: true })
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
