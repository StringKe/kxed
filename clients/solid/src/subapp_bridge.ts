import { createRoot, createSignal, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'
import type { SafeAreaInsets } from './platform_detect.js'
import { createPortClient, type PortClient } from './subapp_port.js'
import {
  toSubAppRpcError,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppTransportMode,
  type SubAppTransportOptions,
  type SubAppWindowLike,
  type SubAppWireMessage,
} from './subapp_types.js'
import { RpcError, type Transport } from './types.js'

/** 创建受限子应用传输层（优先走原生冻结 `window.$kxedSubApp`，否则走沙箱 iframe `MessageChannel`）。 */
export function subAppTransport(options: SubAppTransportOptions = {}): Transport {
  const win = options.window ?? (typeof window !== 'undefined' ? (window as unknown as SubAppWindowLike) : undefined)
  const nativeBridge = options.nativeBridge ?? win?.$kxedSubApp
  if (nativeBridge) {
    return {
      async call(name, input, callOptions) {
        try {
          if (nativeBridge.call) {
            return await nativeBridge.call(name, input, callOptions)
          }
          if (nativeBridge.invoke) {
            return await nativeBridge.invoke('kxed_sub_rpc', { name, input: input ?? null, headers: callOptions.headers })
          }
          throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'window.$kxedSubApp has no call or invoke' })
        } catch (err) {
          throw toSubAppRpcError(err)
        }
      },
      async stream(name, input, callOptions) {
        if (nativeBridge.stream) {
          return await nativeBridge.stream(name, input, callOptions)
        }
        const value = nativeBridge.call
          ? await nativeBridge.call(name, input, callOptions)
          : nativeBridge.invoke
            ? await nativeBridge.invoke('kxed_sub_rpc', { name, input: input ?? null, headers: callOptions.headers })
            : undefined
        return {
          single: { value },
          frames: (async function* () {
            yield { kind: 'item' as const, payload: value }
            yield { kind: 'done' as const }
          })(),
        }
      },
    }
  }

  if (options.port) {
    return createPortClient(options.port, options.timeoutMs ?? 30_000).transport
  }

  throw new RpcError(503, {
    error: 'subapp_bridge_unavailable',
    message: 'neither window.$kxedSubApp nor MessageChannel port is available',
  })
}

export interface SubAppBridge {
  readonly mode: SubAppTransportMode
  readonly appId: string
  readonly version?: string
  readonly capabilities: Accessor<readonly string[]>
  readonly safeArea: Accessor<SafeAreaInsets>
  readonly hidden: Accessor<boolean>
  readonly transport: Transport
  requestPayment(order: unknown): Promise<unknown>
  requestCapability<T = unknown>(capability: string, payload?: unknown): Promise<T>
  notifyReady(): Promise<void>
  close(): Promise<void>
  onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void
  dispose(): void
}

const ZERO_INSETS: SafeAreaInsets = { top: 0, right: 0, bottom: 0, left: 0 }

/** 子应用侧统一宿主桥接 SDK：统一屏蔽原生 `atDocumentStart` 冻结对象与 `iframe` `MessageChannel` 差异。 */
export function createSubAppBridge(options: SubAppTransportOptions = {}): SubAppBridge {
  const win = options.window ?? (typeof window !== 'undefined' ? (window as unknown as SubAppWindowLike) : undefined)
  const nativeBridge = options.nativeBridge ?? win?.$kxedSubApp
  const lifecycleListeners = new Set<(event: SubAppLifecycleEvent) => void>()

  let disposeRoot = () => {}
  let portClient: PortClient | null = null
  let unsubNativeLifecycle: (() => void) | undefined
  let disposed = false

  return createRoot((dispose) => {
    disposeRoot = dispose
    const initialSafeArea: SafeAreaInsets = {
      ...ZERO_INSETS,
      ...nativeBridge?.safeArea,
    }
    const [capabilities, setCapabilities] = createSignal<readonly string[]>(
      nativeBridge?.capabilities ?? nativeBridge?.permissions ?? [],
    )
    const [safeArea, setSafeArea] = createSignal<SafeAreaInsets>(initialSafeArea)
    const [hidden, setHidden] = createSignal(false)

    const dispatchLifecycle = (event: SubAppLifecycleEvent) => {
      flushWrite(() => {
        if (event.type === 'pause') setHidden(true)
        else if (event.type === 'resume') setHidden(false)
        else if (event.type === 'safe_area' && event.safeArea) {
          setSafeArea((prev) => ({ ...prev, ...event.safeArea }))
        }
      })
      for (const listener of lifecycleListeners) {
        listener(event)
      }
    }

    let mode: SubAppTransportMode = 'standalone'
    let transport: Transport

    if (nativeBridge) {
      mode = 'native'
      transport = subAppTransport({ nativeBridge })
      unsubNativeLifecycle = nativeBridge.onLifecycle?.(dispatchLifecycle)
    } else if (options.port) {
      mode = 'iframe'
      portClient = createPortClient(options.port, options.timeoutMs ?? 30_000)
      transport = portClient.transport
      portClient.onLifecycle(dispatchLifecycle)
    } else if (typeof MessageChannel !== 'undefined' && win?.parent && options.expectedHostOrigin) {
      if (options.expectedHostOrigin === '*') {
        throw new RpcError(403, {
          error: 'sub_app_origin_required',
          message: 'expectedHostOrigin must not be wildcard *',
        })
      }
      mode = 'iframe'
      const channel = new MessageChannel()
      portClient = createPortClient(channel.port1 as unknown as SubAppMessagePortLike, options.timeoutMs ?? 30_000)
      transport = portClient.transport
      portClient.onLifecycle(dispatchLifecycle)

      const onAck = (event: { origin: string; source: unknown; data: unknown }) => {
        if (event.origin !== options.expectedHostOrigin || event.source !== win.parent) return
        const msg = event.data as Partial<SubAppWireMessage> | null
        if (!msg || msg.channel !== 'kxed_sub_rpc' || msg.type !== 'handshake_ack') return
        flushWrite(() => {
          if (msg.capabilities) setCapabilities(msg.capabilities)
          if (msg.safeArea) setSafeArea((prev) => ({ ...prev, ...msg.safeArea }))
        })
      }
      win.addEventListener?.('message', onAck)
      win.parent.postMessage(
        { channel: 'kxed_sub_rpc', type: 'handshake_init', appId: options.appId ?? '' },
        options.expectedHostOrigin,
        [channel.port2],
      )
      const prevDispose = disposeRoot
      disposeRoot = () => {
        win.removeEventListener?.('message', onAck)
        prevDispose()
      }
    } else {
      transport = {
        async call() {
          throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'subapp bridge not connected' })
        },
        async stream() {
          throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'subapp bridge not connected' })
        },
      }
    }

    return {
      mode,
      appId: nativeBridge?.appId ?? options.appId ?? '',
      version: nativeBridge?.version,
      capabilities,
      safeArea,
      hidden,
      transport,
      async requestPayment(order: unknown) {
        if (nativeBridge?.requestPayment) return nativeBridge.requestPayment(order)
        if (portClient) return portClient.sendRequest({ type: 'capability', capability: 'payment.request', payload: order })
        return transport.call('payment.request', order, {})
      },
      async requestCapability<T = unknown>(capability: string, payload?: unknown): Promise<T> {
        if (portClient) return (await portClient.sendRequest({ type: 'capability', capability, payload })) as T
        return (await transport.call(capability, payload, {})) as T
      },
      async notifyReady() {
        if (nativeBridge?.notifyReady) {
          await nativeBridge.notifyReady()
          return
        }
        if (portClient) await portClient.sendRequest({ type: 'notify_ready' })
      },
      async close() {
        if (nativeBridge?.close) {
          await nativeBridge.close()
          return
        }
        if (portClient) await portClient.sendRequest({ type: 'close' })
      },
      onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void {
        lifecycleListeners.add(listener)
        return () => lifecycleListeners.delete(listener)
      },
      dispose() {
        if (disposed) return
        disposed = true
        unsubNativeLifecycle?.()
        portClient?.dispose()
        lifecycleListeners.clear()
        disposeRoot()
      },
    }
  })
}
