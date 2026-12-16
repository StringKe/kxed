import { createRoot, createSignal, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'
import type { SafeAreaInsets } from './platform_detect.js'
import {
  ZERO_SUBAPP_INSETS,
  createDeferred,
  mergeInitialContext,
  normalizeAllowedOrigins,
  normalizePlayerInfo,
  normalizeSafeAreaInsets,
  normalizeTextDirection,
  startIframeHandshake,
} from './subapp_handshake.js'
import { createPortClient, type PortClient } from './subapp_port.js'
import {
  SUBAPP_PROTOCOL_VERSION,
  toSubAppRpcError,
  type SubAppInitialContext,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppPlayerInfo,
  type SubAppTextDirection,
  type SubAppTransportMode,
  type SubAppTransportOptions,
  type SubAppWindowLike,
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
          if (nativeBridge.call) return await nativeBridge.call(name, input, callOptions)
          if (nativeBridge.invoke) {
            return await nativeBridge.invoke('kxed_sub_rpc', { name, input: input ?? null, headers: callOptions.headers })
          }
          throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'window.$kxedSubApp has no call or invoke' })
        } catch (err) {
          throw toSubAppRpcError(err)
        }
      },
      async stream(name, input, callOptions) {
        if (nativeBridge.stream) return await nativeBridge.stream(name, input, callOptions)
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

  if (options.port) return createPortClient(options.port, options.timeoutMs ?? 30_000).transport
  throw new RpcError(503, {
    error: 'subapp_bridge_unavailable',
    message: 'neither window.$kxedSubApp nor MessageChannel port is available',
  })
}

export interface SubAppBridge {
  readonly mode: SubAppTransportMode
  readonly appId: string
  readonly version?: string
  readonly protocolVersion: Accessor<number>
  readonly ready: Accessor<boolean>
  readonly context: Accessor<SubAppInitialContext>
  readonly capabilities: Accessor<readonly string[]>
  readonly safeArea: Accessor<SafeAreaInsets>
  readonly hidden: Accessor<boolean>
  readonly locale: Accessor<string>
  readonly dir: Accessor<SubAppTextDirection>
  readonly regionCode: Accessor<string | undefined>
  readonly muted: Accessor<boolean>
  readonly player: Accessor<SubAppPlayerInfo>
  readonly transport: Transport
  whenReady(timeoutMs?: number): Promise<SubAppInitialContext>
  requestPayment(order: unknown): Promise<unknown>
  requestCapability<T = unknown>(capability: string, payload?: unknown): Promise<T>
  notifyReady(): Promise<void>
  close(reason?: string): Promise<void>
  onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void
  dispose(): void
}

const DEFAULT_HANDSHAKE_TIMEOUT_MS = 5_000

const standaloneTransport: Transport = {
  async call() {
    throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'subapp bridge not connected' })
  },
  async stream() {
    throw new RpcError(503, { error: 'subapp_bridge_unavailable', message: 'subapp bridge not connected' })
  },
}

/** 子应用侧统一宿主桥接 SDK：统一屏蔽原生 `atDocumentStart` 冻结对象与 `iframe` `MessageChannel` 差异。 */
export function createSubAppBridge(options: SubAppTransportOptions = {}): SubAppBridge {
  const win = options.window ?? (typeof window !== 'undefined' ? (window as unknown as SubAppWindowLike) : undefined)
  const nativeBridge = options.nativeBridge ?? win?.$kxedSubApp
  const allowedOrigins = normalizeAllowedOrigins(options.expectedHostOrigin, options.expectedHostOrigins)
  const requestedProtocol = options.protocolVersion ?? SUBAPP_PROTOCOL_VERSION
  const minProtocol = options.minProtocolVersion ?? requestedProtocol
  const lifecycleListeners = new Set<(event: SubAppLifecycleEvent) => void>()

  let disposeRoot = () => {}
  let portClient: PortClient | null = null
  let unsubNativeLifecycle: (() => void) | undefined
  let cleanupHandshake = () => {}
  let disposed = false
  const readyDeferred = createDeferred<SubAppInitialContext>()

  return createRoot((dispose) => {
    disposeRoot = dispose
    const needsIframeHandshake =
      !nativeBridge && !options.port && typeof MessageChannel !== 'undefined' && Boolean(win?.parent) && allowedOrigins.length > 0
    const initialMode: SubAppTransportMode = nativeBridge
      ? 'native'
      : options.port || needsIframeHandshake
        ? 'iframe'
        : 'standalone'

    let currentMode: SubAppTransportMode = initialMode
    let resolvedVersion = nativeBridge?.version ?? options.version
    let handshakeSettled = !needsIframeHandshake

    const baseContext: SubAppInitialContext = {
      protocolVersion: nativeBridge?.protocolVersion ?? requestedProtocol,
      mode: initialMode,
      appId: nativeBridge?.appId ?? options.appId ?? '',
      version: resolvedVersion,
      locale: nativeBridge?.locale ?? options.locale ?? 'en',
      dir: normalizeTextDirection(nativeBridge?.dir ?? options.dir),
      regionCode: nativeBridge?.regionCode ?? options.regionCode,
      muted: nativeBridge?.muted ?? options.muted ?? false,
      safeArea: normalizeSafeAreaInsets(ZERO_SUBAPP_INSETS, nativeBridge?.safeArea),
      player: normalizePlayerInfo(nativeBridge?.player),
      capabilities: [...(nativeBridge?.capabilities ?? nativeBridge?.permissions ?? [])],
      launchParams: { ...(nativeBridge?.launchParams ?? options.launchParams) },
    }

    const [protocolVersion, setProtocolVersion] = createSignal(baseContext.protocolVersion)
    const [ready, setReady] = createSignal(!needsIframeHandshake)
    const [context, setContext] = createSignal<SubAppInitialContext>(baseContext)
    const [capabilities, setCapabilities] = createSignal<readonly string[]>(baseContext.capabilities)
    const [safeArea, setSafeArea] = createSignal<SafeAreaInsets>(baseContext.safeArea)
    const [hidden, setHidden] = createSignal(false)
    const [locale, setLocale] = createSignal(baseContext.locale)
    const [dir, setDir] = createSignal<SubAppTextDirection>(baseContext.dir)
    const [regionCode, setRegionCode] = createSignal<string | undefined>(baseContext.regionCode)
    const [muted, setMuted] = createSignal(baseContext.muted)
    const [player, setPlayer] = createSignal<SubAppPlayerInfo>(baseContext.player)

    const settleReady = (next: SubAppInitialContext) => {
      if (handshakeSettled) return
      handshakeSettled = true
      cleanupHandshake()
      resolvedVersion = next.version ?? resolvedVersion
      currentMode = next.mode
      flushWrite(() => {
        setProtocolVersion(next.protocolVersion)
        setContext(next)
        setCapabilities(next.capabilities)
        setSafeArea(next.safeArea)
        setLocale(next.locale)
        setDir(next.dir)
        setRegionCode(next.regionCode)
        setMuted(next.muted)
        setPlayer(next.player)
        setReady(true)
      })
      readyDeferred.resolve(next)
    }

    const dispatchLifecycle = (event: SubAppLifecycleEvent) => {
      flushWrite(() => {
        if (event.type === 'pause') setHidden(true)
        else if (event.type === 'resume') setHidden(false)
        else if (event.type === 'safe_area' && event.safeArea) {
          const next = normalizeSafeAreaInsets(safeArea(), event.safeArea)
          setSafeArea(next)
          setContext((prev) => ({ ...prev, safeArea: next }))
        } else if (event.type === 'locale_change') {
          const nextDir = event.dir ? normalizeTextDirection(event.dir) : dir()
          const nextRegion = event.regionCode ?? regionCode()
          setLocale(event.locale)
          setDir(nextDir)
          setRegionCode(nextRegion)
          setContext((prev) => ({ ...prev, locale: event.locale, dir: nextDir, regionCode: nextRegion }))
        } else if (event.type === 'audio_change') {
          setMuted(event.muted)
          setContext((prev) => ({ ...prev, muted: event.muted }))
        } else if (event.type === 'account_change') {
          const nextPlayer = normalizePlayerInfo(event.player)
          setPlayer(nextPlayer)
          setContext((prev) => ({ ...prev, player: nextPlayer }))
        }
      })
      for (const listener of lifecycleListeners) listener(event)
    }

    let baseTransport: Transport = standaloneTransport
    const attachPortClient = (port: SubAppMessagePortLike) => {
      portClient = createPortClient(port, options.timeoutMs ?? 30_000)
      baseTransport = portClient.transport
      portClient.onLifecycle(dispatchLifecycle)
    }

    if (nativeBridge) {
      baseTransport = subAppTransport({ nativeBridge })
      unsubNativeLifecycle = nativeBridge.onLifecycle?.(dispatchLifecycle)
      readyDeferred.resolve(baseContext)
    } else if (options.port) {
      attachPortClient(options.port)
      readyDeferred.resolve(baseContext)
    } else if (needsIframeHandshake && win) {
      cleanupHandshake = startIframeHandshake({
        win,
        allowedOrigins,
        appId: baseContext.appId,
        version: resolvedVersion,
        requestedProtocol,
        minProtocol,
        onPortAttached: attachPortClient,
        onAck: (patch) => settleReady(mergeInitialContext(context(), patch)),
        onReject: (err) => {
          if (handshakeSettled) return
          handshakeSettled = true
          portClient?.dispose()
          portClient = null
          baseTransport = standaloneTransport
          readyDeferred.reject(err)
        },
      })
    } else {
      readyDeferred.resolve(baseContext)
    }

    const transport: Transport = {
      call: (name, input, callOptions) => baseTransport.call(name, input, callOptions),
      stream: (name, input, callOptions) => baseTransport.stream(name, input, callOptions),
    }

    return {
      get mode() {
        return currentMode
      },
      appId: baseContext.appId,
      get version() {
        return resolvedVersion
      },
      protocolVersion,
      ready,
      context,
      capabilities,
      safeArea,
      hidden,
      locale,
      dir,
      regionCode,
      muted,
      player,
      transport,
      whenReady(timeoutMs?: number): Promise<SubAppInitialContext> {
        if (handshakeSettled) return readyDeferred.promise
        const limit = timeoutMs ?? options.handshakeTimeoutMs ?? DEFAULT_HANDSHAKE_TIMEOUT_MS
        if (limit <= 0) return readyDeferred.promise
        return new Promise<SubAppInitialContext>((resolve, reject) => {
          const timer = setTimeout(() => {
            if (!handshakeSettled) {
              portClient?.dispose()
              portClient = null
              baseTransport = standaloneTransport
              settleReady({ ...context(), mode: 'standalone' })
            }
            resolve(context())
          }, limit)
          readyDeferred.promise.then(
            (ctx) => {
              clearTimeout(timer)
              resolve(ctx)
            },
            (err) => {
              clearTimeout(timer)
              reject(err)
            },
          )
        })
      },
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
      async close(reason?: string) {
        if (nativeBridge?.close) {
          await nativeBridge.close(reason)
          return
        }
        if (portClient) await portClient.sendRequest({ type: 'close', ...(reason ? { reason } : {}) })
      },
      onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void {
        lifecycleListeners.add(listener)
        return () => lifecycleListeners.delete(listener)
      },
      dispose() {
        if (disposed) return
        disposed = true
        cleanupHandshake()
        unsubNativeLifecycle?.()
        portClient?.dispose()
        portClient = null
        lifecycleListeners.clear()
        disposeRoot()
      },
    }
  })
}
