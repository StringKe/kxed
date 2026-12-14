// 自研 `kxed-webview` 双向异步 IPC 通道传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { ACK_EVERY, assertOnline, cancelledError, disconnected, frameQueue, headerOf, isUpgradeRequired, mergeHeaders, notifyUpgrade, parseApiVersion, single, toRpcError } from './shared'
import type { CallOptions, Frame, FrameStream, ProcedureKind, Transport } from './shared'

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
