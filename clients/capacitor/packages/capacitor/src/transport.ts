import { resolvePlugin } from './plugins.js'
import {
  buildRpcCallHeaders,
  createStreamInbox,
  isUpgradeRequired,
  toRpcError,
  type StreamInbox,
} from './transport-utils.js'
import {
  cancelledError,
  isRpcError,
  offlineError,
  RpcError,
  type Frame,
  type FrameStream,
  type KxedRpcPlugin,
  type KxedRpcStreamFrameEvent,
  type PluginListenerHandle,
  type Transport,
} from './types.js'

const ACK_EVERY = 32

export interface CapacitorTransportOptions {
  plugin?: KxedRpcPlugin
  baseUrl?: string
  wsUrl?: string
  transportMode?: 'http' | 'ws' | 'auto'
  apiVersion?: number
  headers?: Record<string, string>
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}

export function capacitorTransport(options: CapacitorTransportOptions = {}): Transport {
  const plugin = resolvePlugin<KxedRpcPlugin>('KxedRpc', options.plugin)
  let seq = 0
  const nextCallId = () => `cap-${Date.now().toString(36)}-${(seq++).toString(36)}`

  const inboxes = new Map<string, StreamInbox>()
  let activeStreams = 0
  let listenerPromise: Promise<PluginListenerHandle> | undefined

  const throwIfAborted = (signal?: AbortSignal) => {
    if (signal?.aborted) {
      throw isRpcError(signal.reason) ? signal.reason : cancelledError()
    }
  }

  const releaseUnusedListener = async (handle?: PluginListenerHandle) => {
    if (activeStreams > 0 || inboxes.size > 0) return
    listenerPromise = undefined
    await handle?.remove().catch(() => undefined)
  }

  const ensureListener = () => {
    if (!listenerPromise) {
      listenerPromise = plugin
        .addListener('kxedRpcFrame', (event: KxedRpcStreamFrameEvent) => {
          const inbox = inboxes.get(event.callId)
          if (!inbox) return
          if (event.frame.kind === 'error') {
            const rpcErr = new RpcError(event.frame.payload.status ?? 0, event.frame.payload)
            if (isUpgradeRequired(rpcErr)) {
              void Promise.resolve(options.onUpgradeRequired?.(rpcErr)).catch(() => undefined)
            }
          }
          inbox.push(event.frame)
          if (event.frame.kind === 'done' || event.frame.kind === 'error') {
            inboxes.delete(event.callId)
          }
        })
        .catch((err) => {
          listenerPromise = undefined
          throw err
        })
    }
    return listenerPromise
  }

  const assertOnline = async () => {
    if (options.isOnline) {
      const online = await options.isOnline()
      if (!online) throw offlineError()
      return
    }
    const nav = (globalThis as { navigator?: { onLine?: boolean } }).navigator
    if (nav && nav.onLine === false) {
      throw offlineError()
    }
  }

  const notifyIfUpgrade = async (err: RpcError): Promise<never> => {
    if (isUpgradeRequired(err)) {
      await Promise.resolve(options.onUpgradeRequired?.(err)).catch(() => undefined)
    }
    throw err
  }

  return {
    async call(name, input, callOptions) {
      const signal = callOptions.signal
      throwIfAborted(signal)
      await assertOnline()
      throwIfAborted(signal)

      const callId = nextCallId()
      const meta = buildRpcCallHeaders(options.headers, options.apiVersion, callOptions)

      return new Promise((resolve, reject) => {
        let settled = false
        const onAbort = () => {
          if (settled) return
          settled = true
          void plugin.cancelStream({ callId }).catch(() => undefined)
          reject(isRpcError(signal?.reason) ? signal.reason : cancelledError())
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
              resolve(res.result)
            },
            async (rawErr) => {
              if (settled) return
              settled = true
              const rpcErr = toRpcError(rawErr)
              try {
                await notifyIfUpgrade(rpcErr)
              } catch (finalErr) {
                reject(finalErr)
              }
            },
          )
          .finally(() => {
            signal?.removeEventListener('abort', onAbort)
          })
      })
    },

    async stream(name, input, callOptions): Promise<FrameStream> {
      const signal = callOptions.signal
      throwIfAborted(signal)
      await assertOnline()
      throwIfAborted(signal)

      activeStreams += 1
      let released = false
      const releaseStream = () => {
        if (released) return
        released = true
        activeStreams = Math.max(0, activeStreams - 1)
      }

      let listenerHandle: PluginListenerHandle | undefined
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
      const inbox = createStreamInbox()
      inboxes.set(callId, inbox)

      const meta = buildRpcCallHeaders(options.headers, options.apiVersion, callOptions)
      const onAbort = () => {
        inboxes.delete(callId)
        releaseStream()
        void plugin.cancelStream({ callId }).catch(() => undefined)
        inbox.fail(isRpcError(signal?.reason) ? signal.reason : cancelledError())
      }
      signal?.addEventListener('abort', onAbort, { once: true })

      let started: Awaited<ReturnType<KxedRpcPlugin['startStream']>>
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
      } catch (rawErr) {
        inboxes.delete(callId)
        releaseStream()
        signal?.removeEventListener('abort', onAbort)
        return notifyIfUpgrade(toRpcError(rawErr))
      }

      if (started.single) {
        inboxes.delete(callId)
        releaseStream()
        signal?.removeEventListener('abort', onAbort)
        const singleValue = started.single.value
        return {
          kind: started.kind,
          single: started.single,
          frames: (async function* (): AsyncGenerator<Frame> {
            yield { kind: 'item', payload: singleValue }
            yield { kind: 'done' }
          })(),
        }
      }

      let consumed = 0
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await inbox.shift()
          if (frame.kind === 'item') {
            consumed += 1
            if (consumed % ACK_EVERY === 0) {
              void plugin.ackStream({ callId, n: ACK_EVERY }).catch(() => undefined)
            }
          }
          if (frame.kind === 'done' || frame.kind === 'error') {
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
          inbox.close()
          void plugin.cancelStream({ callId }).catch(() => undefined)
          return { value: undefined, done: true }
        },
      }

      return { kind: started.kind, frames }
    },
  }
}
