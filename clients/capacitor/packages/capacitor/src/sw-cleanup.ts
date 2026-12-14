import { isNativeCapacitorHost, resolvePlugin } from './plugins.js'
import { capacitorTransport, type CapacitorTransportOptions } from './transport.js'
import type {
  KxedRpcPlugin,
  KxedUpdaterPlugin,
  Transport,
  UpdaterConfigureOptions,
} from './types.js'
import { KxedUpdaterClient } from './updater.js'

export interface ServiceWorkerCleanupResult {
  unregisteredCount: number
  deletedCacheKeys: string[]
}

export interface ServiceWorkerEnvLike {
  serviceWorker?: {
    getRegistrations: () => Promise<Array<{ scope?: string; unregister: () => Promise<boolean> }>>
  }
  caches?: {
    keys: () => Promise<string[]>
    delete: (cacheName: string) => Promise<boolean>
  }
}

/** Unregisters residual Service Workers and SW cache buckets on native shell boot. */
export async function unregisterResidualServiceWorkers(
  env: ServiceWorkerEnvLike = globalThis as unknown as ServiceWorkerEnvLike,
  cachePrefix = 'kxed-app-',
): Promise<ServiceWorkerCleanupResult> {
  let unregisteredCount = 0
  const deletedCacheKeys: string[] = []

  if (env.serviceWorker && typeof env.serviceWorker.getRegistrations === 'function') {
    const registrations = await env.serviceWorker.getRegistrations()
    for (const registration of registrations) {
      const ok = await registration.unregister().catch(() => false)
      if (ok) unregisteredCount += 1
    }
  }

  if (env.caches && typeof env.caches.keys === 'function') {
    const keys = await env.caches.keys()
    for (const key of keys) {
      if (key.startsWith(cachePrefix) || key.startsWith('workbox-') || key.includes('sw-')) {
        const deleted = await env.caches.delete(key).catch(() => false)
        if (deleted) deletedCacheKeys.push(key)
      }
    }
  }

  return { unregisteredCount, deletedCacheKeys }
}

export interface InitCapacitorShellOptions {
  baseUrl: string
  wsUrl?: string
  appId: string
  channel: string
  publicKeyBase64: string
  runtimeVersion: string
  apiVersion?: number
  readyTimeoutMs?: number
  loginContracts?: string[]
  logoutContracts?: string[]
  rpcPlugin?: KxedRpcPlugin
  updaterPlugin?: KxedUpdaterPlugin
  serviceWorkerEnv?: ServiceWorkerEnvLike
  forceCleanupServiceWorkers?: boolean
  transportOptions?: Omit<CapacitorTransportOptions, 'plugin' | 'baseUrl' | 'wsUrl' | 'apiVersion'>
}

export interface CapacitorShellHandle {
  transport: Transport
  updater: KxedUpdaterClient
  notifyReady: () => Promise<{ confirmed: boolean; activeSlot: string; build: number }>
  swCleanup: ServiceWorkerCleanupResult
}

/** Unified native shell initializer: cleans SW, configures RPC & Updater, and wires 426 checks. */
export async function initCapacitorShell(options: InitCapacitorShellOptions): Promise<CapacitorShellHandle> {
  const shouldCleanSw = options.forceCleanupServiceWorkers ?? isNativeCapacitorHost()
  const swCleanup = shouldCleanSw
    ? await unregisterResidualServiceWorkers(options.serviceWorkerEnv)
    : { unregisteredCount: 0, deletedCacheKeys: [] }

  const rpcPlugin = resolvePlugin<KxedRpcPlugin>('KxedRpc', options.rpcPlugin)
  const updater = new KxedUpdaterClient(options.updaterPlugin)

  await rpcPlugin.configure({
    baseUrl: options.baseUrl,
    wsUrl: options.wsUrl,
    apiVersion: options.apiVersion,
    loginContracts: options.loginContracts ?? ['auth.login', 'login'],
    logoutContracts: options.logoutContracts ?? ['auth.logout', 'logout'],
  })

  const updaterConfig: UpdaterConfigureOptions = {
    baseUrl: options.baseUrl,
    appId: options.appId,
    channel: options.channel,
    publicKeyBase64: options.publicKeyBase64,
    runtimeVersion: options.runtimeVersion,
    readyTimeoutMs: options.readyTimeoutMs ?? 10_000,
  }
  await updater.configure(updaterConfig)

  const transport = capacitorTransport({
    ...options.transportOptions,
    plugin: rpcPlugin,
    baseUrl: options.baseUrl,
    wsUrl: options.wsUrl,
    apiVersion: options.apiVersion,
    onUpgradeRequired: async (err) => {
      await options.transportOptions?.onUpgradeRequired?.(err)
      await updater.checkForUpdate().catch(() => undefined)
    },
  })

  return {
    transport,
    updater,
    notifyReady: () => updater.notifyReady(),
    swCleanup,
  }
}
