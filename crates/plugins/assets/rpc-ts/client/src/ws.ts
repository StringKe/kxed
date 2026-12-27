// procedure 的 WebSocket 传输：一条连接按 corr 多路复用调用，支持握手超时、单流首帧超时、首条数据总预算、无 seq 流显式策略与 dispose 零发送守卫。
import { isRpcError, RpcError } from './errors'
import { abortReason, disconnected, invalidStreamCursor, RECONNECT, streamExpected } from './shared'
import type { CallOptions, FrameStream, ProcedureKind, Transport } from './shared'
import { runWsSubscription } from './ws_subscription'
import { connectFailedError, connectTimeoutError, createFirstItemBudget, disposedError, firstFrameTimeoutError, firstItemTimeoutError, Inbox, inFlightAbortError, isConnectFailure, isWsStreamTimeoutError, normalizeErrorBody, raceConnect, resolveUnsequencedPolicy, terminalClose, wsMeta } from './ws_support'
import type { WsCloseEvent, WsOptions, WsSubscriptionStateEvent, WsTransport } from './ws_support'

// kxed:reexports-begin
export { WS_CONNECT_TIMEOUT } from './shared'
export { DISPOSED, WS_FIRST_FRAME_TIMEOUT, WS_FIRST_ITEM_TIMEOUT, WS_STREAM_CLOSED } from './ws_support'
export type { WsUnsequencedDoneMode, WsUnsequencedErrorMode, WsUnsequencedStreamPolicy, WsUnsequencedTimeoutMode } from './shared'
export type { WsCloseEvent, WsOptions, WsSubscriptionState, WsSubscriptionStateEvent, WsTransport } from './ws_support'
// kxed:reexports-end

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
