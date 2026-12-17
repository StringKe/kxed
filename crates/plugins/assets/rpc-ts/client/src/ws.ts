// procedure 的 WebSocket 传输：一条连接按 corr 多路复用调用，支持握手超时、单流首帧超时、订阅重连状态与 dispose 零发送守卫。
import { isRpcError, RpcError } from './errors'
import { disconnected } from './runtime'
import type { CallOptions, Frame, FrameStream, Transport } from './runtime'
import { abortReason, connectTimeoutError, disposedError, firstFrameTimeoutError, Inbox, normalizeErrorBody, terminalClose, WS_CONNECT_TIMEOUT, wsMeta } from './ws_support'
import type { WsCloseEvent, WsOptions, WsSubscriptionStateEvent, WsTransport } from './ws_support'

// kxed:reexports-begin
export { DISPOSED, WS_CONNECT_TIMEOUT, WS_FIRST_FRAME_TIMEOUT } from './ws_support'
export type { WsCloseEvent, WsOptions, WsSubscriptionState, WsSubscriptionStateEvent, WsTransport } from './ws_support'
// kxed:reexports-end

/** `wsTransport('/_rpc/ws')`：连接懒建立，调用按 corr 复用；断线让在途调用以 `rpc_disconnected` 失败，下一次调用重连；终局关闭码或 `dispose()` 停止重连。 */
export function wsTransport(url = '/_rpc/ws', options: WsOptions = {}): WsTransport {
  let ready: Promise<WebSocket> | undefined
  let activeSocket: WebSocket | undefined
  let rejectOpening: ((error: RpcError) => void) | undefined
  let connectTimer: ReturnType<typeof setTimeout> | undefined
  let terminal: RpcError | undefined
  let disposed = false
  let corr = 1
  const pending = new Map<number, Inbox>()

  const clearConnectTimer = () => {
    if (connectTimer !== undefined) {
      clearTimeout(connectTimer)
      connectTimer = undefined
    }
  }

  const sendFrame = (ws: WebSocket, frame: Record<string, unknown>): boolean => {
    if (disposed || activeSocket !== ws) return false
    ws.send(JSON.stringify(frame))
    return true
  }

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

  const notifySubState = (event: WsSubscriptionStateEvent) => {
    try {
      options.onSubscriptionState?.(event)
    } catch {
      // 调用方回调异常不影响订阅状态机推进。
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
    inbox.push({ kind: 'error', payload: normalizeErrorBody(message.payload) })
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
      const ws = (options.socket ?? ((u, p) => new WebSocket(u, p)))(url, protocols)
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
          try {
            ws.close?.(1000, 'connect_timeout')
          } catch {
            // 底层已关闭或测试桩未实现 close 时忽略。
          }
          const error = connectTimeoutError(ms)
          reject(error)
          notifyClose({ code: 1000, reason: 'connect_timeout', wasClean: false, error, disposed: false })
        }, ms)
      }
      ws.onopen = () => {
        if (disposed || activeSocket !== ws) return
        opened = true
        clearConnectTimer()
        rejectOpening = undefined
        resolve(ws)
      }
      ws.onerror = () => {
        if (disposed || activeSocket !== ws) return
        if (!opened) {
          clearConnectTimer()
          reject(disconnected('the WebSocket failed to open'))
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

  const start = async (name: string, input: unknown, call: CallOptions, resumeFrom?: number, firstFrameTimeoutMs?: number) => {
    const ws = await waitForConnect(call.signal)
    if (call.signal?.aborted) throw abortReason(call.signal)
    if (disposed || activeSocket !== ws) throw terminal ?? disposedError()
    const id = corr++
    let firstFrameTimer: ReturnType<typeof setTimeout> | undefined
    const clearFirstFrameTimer = () => {
      if (firstFrameTimer !== undefined) {
        clearTimeout(firstFrameTimer)
        firstFrameTimer = undefined
      }
    }
    const onAbort = () => {
      if (!pending.delete(id)) return
      clearFirstFrameTimer()
      inbox.fail(disconnected('the call was cancelled'))
      try {
        sendFrame(ws, { corr: id, kind: 'cancel' })
      } catch {
        // 连接已在关闭中：取消已经生效，不必再送。
      }
    }
    const inbox = new Inbox(() => {
      clearFirstFrameTimer()
      call.signal?.removeEventListener('abort', onAbort)
    }, clearFirstFrameTimer)
    pending.set(id, inbox)
    call.signal?.addEventListener('abort', onAbort, { once: true })
    try {
      const frame: Record<string, unknown> = { corr: id, kind: 'call', name, ...wsMeta(call.headers) }
      if (input !== undefined) frame.input = input
      if (typeof resumeFrom === 'number') frame.resume_from = resumeFrom
      if (!sendFrame(ws, frame)) {
        pending.delete(id)
        inbox.fail(terminal ?? disposedError())
        return inbox
      }
      if (typeof firstFrameTimeoutMs === 'number' && firstFrameTimeoutMs > 0) {
        firstFrameTimer = setTimeout(() => {
          firstFrameTimer = undefined
          if (!pending.delete(id)) return
          inbox.fail(firstFrameTimeoutError(name, firstFrameTimeoutMs))
          try {
            sendFrame(ws, { corr: id, kind: 'cancel' })
          } catch {
            // 连接已关闭时忽略单流取消帧。
          }
        }, firstFrameTimeoutMs)
      }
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
      const firstFrameMs = options.streamFirstFrameTimeoutMs
      notifySubState({ name, state: 'subscribing', attempt: 0 })
      let opened: Inbox
      try {
        opened = await start(name, input, call, undefined, firstFrameMs)
      } catch (error) {
        notifySubState({ name, state: 'closed', attempt: 0, error: error instanceof RpcError ? error : undefined })
        throw error
      }
      return {
        frames: resumable(
          name,
          opened,
          (after) => start(name, input, call, after, firstFrameMs),
          call.signal,
          () => disposed,
          notifySubState,
        ),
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
      try {
        socket.close?.(1000, closeReason)
      } catch {
        // 底层已关闭或测试桩未实现 close 时忽略。
      }
      notifyClose({ code: 1000, reason: closeReason, wasClean: true, error, disposed: true })
    },
  }
}

/** 可靠订阅断线后带最后一个 `seq` 重订并上报重连状态；普通流与还没见过序号的流照常把断开交给调用方。 */
async function* resumable(name: string, first: Inbox, resume: (after: number) => Promise<Inbox>, signal: AbortSignal | undefined, isDisposed: () => boolean, onState: (event: WsSubscriptionStateEvent) => void): AsyncGenerator<Frame> {
  let inbox = first
  let lastSeq: number | undefined
  let attempt = 0
  let active = false
  let closedError: RpcError | undefined
  try {
    for (;;) {
      try {
        for (;;) {
          const next = await inbox.next()
          if (next.done) return
          const frame = next.value
          if (frame.kind === 'item') {
            if (typeof frame.seq === 'number') lastSeq = frame.seq
            if (!active) {
              active = true
              onState({ name, state: 'active', attempt, lastSeq })
            }
          } else if (frame.kind === 'error') {
            closedError = new RpcError(frame.payload.status ?? 0, frame.payload)
          }
          yield frame
        }
      } catch (error) {
        if (!isRpcError(error, 'rpc_disconnected') || lastSeq === undefined || signal?.aborted || isDisposed()) {
          if (error instanceof RpcError) closedError = error
          throw error
        }
        active = false
        attempt += 1
        onState({ name, state: 'reconnecting', attempt, lastSeq, error })
        inbox = await resume(lastSeq)
      }
    }
  } finally {
    await inbox.return()
    onState({ name, state: 'closed', attempt, lastSeq, error: closedError })
  }
}

/** 优先使用 WebSocket，建连失败或握手超时时回落到 HTTP；WebSocket 首次建连成功后固定使用 WebSocket，已建立的连接不受影响。 */
export function autoTransport(ws: Transport, http: Transport): Transport {
  let state: 'unknown' | 'ws' | 'http' = 'unknown'
  const run = async <T>(send: (transport: Transport) => Promise<T>): Promise<T> => {
    if (state === 'http') return send(http)
    try {
      const result = await send(ws)
      state = 'ws'
      return result
    } catch (error) {
      const fallback = isRpcError(error, 'rpc_disconnected') || isRpcError(error, WS_CONNECT_TIMEOUT)
      if (state === 'ws' || !fallback) throw error
      state = 'http'
      return send(http)
    }
  }
  return {
    call: (name, input, call) => run((transport) => transport.call(name, input, call)),
    stream: (name, input, call) => run((transport) => transport.stream(name, input, call)),
  }
}
