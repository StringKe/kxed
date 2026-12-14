// 子应用与小游戏受限 `kxed_sub_rpc` 传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { cancelledError, frameQueue, headerOf, mergeHeaders, notifyUpgrade, parseApiVersion, single, toRpcError } from './shared'
import type { CallOptions, Frame, FrameStream, Transport } from './shared'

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
