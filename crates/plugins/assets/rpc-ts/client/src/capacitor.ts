// Capacitor 原生 `KxedRpc` 插件传输实现。
import { RpcError } from './errors'
import { ACK_EVERY, assertOnline, cancelledError, frameQueue, headerOf, isUpgradeRequired, mergeHeaders, notifyUpgrade, parseApiVersion, single, toRpcError } from './shared'
import type { CallOptions, Frame, FrameStream, ProcedureKind, Transport } from './shared'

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
