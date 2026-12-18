import {
  createFrameQueue,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppWireMessage,
} from './subapp_types.js'
import { RpcError, type CallOptions, type Frame, type Transport } from './types.js'

interface PendingPortCall {
  resolve: (value: unknown) => void
  reject: (reason?: unknown) => void
  timer?: ReturnType<typeof setTimeout>
}

export interface PortClient {
  transport: Transport
  sendRequest(payload: Record<string, unknown>, options?: CallOptions): Promise<unknown>
  onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void
  dispose(): void
}

export function createPortClient(port: SubAppMessagePortLike, timeoutMs: number): PortClient {
  let seq = 0
  const nextId = () => `sub-${Date.now().toString(36)}-${(++seq).toString(36)}`
  const pendingCalls = new Map<string, PendingPortCall>()
  const pendingStreams = new Map<string, ReturnType<typeof createFrameQueue>>()
  const lifecycleListeners = new Set<(event: SubAppLifecycleEvent) => void>()

  const onMessage = (event: { data: unknown }) => {
    const msg = event.data as Partial<SubAppWireMessage> | null
    if (!msg || msg.channel !== 'kxed_sub_rpc') return

    if (msg.type === 'resolve' && msg.callId) {
      const pending = pendingCalls.get(msg.callId)
      if (!pending) return
      pendingCalls.delete(msg.callId)
      if (pending.timer) clearTimeout(pending.timer)
      pending.resolve(msg.result)
      return
    }

    if (msg.type === 'reject' && msg.callId) {
      const pending = pendingCalls.get(msg.callId)
      if (!pending) return
      pendingCalls.delete(msg.callId)
      if (pending.timer) clearTimeout(pending.timer)
      const errBody = msg.error ?? msg.body
      pending.reject(new RpcError(msg.status ?? (errBody?.status as number | undefined) ?? 0, errBody))
      return
    }

    if (msg.type === 'frame' && msg.callId && msg.frame) {
      const stream = pendingStreams.get(msg.callId)
      if (!stream) return
      stream.push(msg.frame)
      if (msg.frame.kind === 'done' || msg.frame.kind === 'error') {
        pendingStreams.delete(msg.callId)
      }
      return
    }

    if (msg.type === 'lifecycle' && msg.event) {
      for (const listener of lifecycleListeners) {
        listener(msg.event)
      }
    }
  }

  if (port.addEventListener) {
    port.addEventListener('message', onMessage)
  } else {
    port.onmessage = onMessage
  }
  port.start?.()

  const sendRequest = (
    payload: Record<string, unknown>,
    options: CallOptions = {},
  ): Promise<unknown> => {
    if (options.signal?.aborted) {
      return Promise.reject(options.signal.reason ?? new RpcError(499, { error: 'rpc_cancelled', message: 'cancelled' }))
    }
    const callId = nextId()
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        pendingCalls.delete(callId)
        if (timer) clearTimeout(timer)
        port.postMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
        reject(options.signal?.reason ?? new RpcError(499, { error: 'rpc_cancelled', message: 'cancelled' }))
      }
      const timer =
        timeoutMs > 0
          ? setTimeout(() => {
              pendingCalls.delete(callId)
              options.signal?.removeEventListener('abort', onAbort)
              reject(new RpcError(504, { error: 'subapp_timeout', message: 'subapp call timed out' }))
            }, timeoutMs)
          : undefined

      options.signal?.addEventListener('abort', onAbort, { once: true })
      pendingCalls.set(callId, {
        resolve: (value) => {
          options.signal?.removeEventListener('abort', onAbort)
          resolve(value)
        },
        reject: (err) => {
          options.signal?.removeEventListener('abort', onAbort)
          reject(err)
        },
        timer,
      })

      port.postMessage({ channel: 'kxed_sub_rpc', callId, ...payload })
    })
  }

  const transport: Transport = {
    call(name, input, options) {
      return sendRequest({ type: 'call', name, input, headers: options.headers }, options)
    },
    async stream(name, input, options) {
      const callId = nextId()
      const queue = createFrameQueue()
      pendingStreams.set(callId, queue)
      const onAbort = () => {
        pendingStreams.delete(callId)
        port.postMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
        queue.push({ kind: 'done' })
      }
      options.signal?.addEventListener('abort', onAbort, { once: true })
      port.postMessage({ channel: 'kxed_sub_rpc', type: 'stream', callId, name, input, headers: options.headers })

      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          return { value: frame, done: false }
        },
        async return() {
          pendingStreams.delete(callId)
          options.signal?.removeEventListener('abort', onAbort)
          port.postMessage({ channel: 'kxed_sub_rpc', type: 'cancel', callId })
          return { value: undefined, done: true }
        },
      }
      return { frames }
    },
  }

  return {
    transport,
    sendRequest,
    onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void {
      lifecycleListeners.add(listener)
      return () => lifecycleListeners.delete(listener)
    },
    dispose() {
      for (const [, pending] of pendingCalls) {
        if (pending.timer) clearTimeout(pending.timer)
        pending.reject(new RpcError(499, { error: 'subapp_disposed', message: 'subapp bridge disposed' }))
      }
      pendingCalls.clear()
      for (const queue of pendingStreams.values()) queue.push({ kind: 'done' })
      pendingStreams.clear()
      lifecycleListeners.clear()
      if (port.removeEventListener) {
        port.removeEventListener('message', onMessage)
      } else if (port.onmessage === onMessage) {
        port.onmessage = null
      }
      port.close?.()
    },
  }
}
