import { detectPlatform, type PlatformGlobals, type PlatformKind } from './platform_detect.js'

export type UpdateKind = 'none' | 'native-bundle' | 'native-runtime' | 'sw-waiting' | 'preload-error'
export type UpdateStatus = 'idle' | 'checking' | 'available' | 'downloading' | 'ready' | 'error'

export interface AvailableUpdateInfo {
  kind: UpdateKind
  version?: string
  build?: number
  minRuntime?: string
  storeUrl?: string
  notes?: string
  mandatory?: boolean
}

export interface NativeUpdaterBridge {
  checkForUpdate?(): Promise<AvailableUpdateInfo | null | undefined>
  applyUpdate?(): Promise<void>
  notifyReady?(): Promise<void>
}

export interface ServiceWorkerLike {
  state?: string
  postMessage(message: unknown): void
  addEventListener?: (type: string, listener: () => void) => void
  removeEventListener?: (type: string, listener: () => void) => void
}

export interface ServiceWorkerRegistrationLike {
  installing?: ServiceWorkerLike | null
  waiting?: ServiceWorkerLike | null
  active?: ServiceWorkerLike | null
  update?: () => Promise<void>
  unregister?: () => Promise<boolean>
  addEventListener?: (type: string, listener: () => void) => void
  removeEventListener?: (type: string, listener: () => void) => void
}

export interface UpdaterWindowLike {
  __TAURI__?: { core?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> } }
  __TAURI_INTERNALS__?: { invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> }
  __kxed_ipc__?: { send?: (msg: unknown) => void; postMessage?: (msg: unknown) => void }
  __KXED_UPDATER__?: NativeUpdaterBridge
  Capacitor?: {
    isNativePlatform?: () => boolean
    getPlatform?: () => string
    Plugins?: {
      KxedUpdater?: NativeUpdaterBridge
    }
  }
  navigator?: {
    userAgent?: string
    serviceWorker?: {
      controller?: unknown
      ready?: Promise<ServiceWorkerRegistrationLike>
      getRegistrations?: () => Promise<Array<ServiceWorkerRegistrationLike>>
      addEventListener?: (type: string, listener: () => void) => void
      removeEventListener?: (type: string, listener: () => void) => void
    }
  }
  document?: {
    hidden?: boolean
    visibilityState?: string
    addEventListener?: (type: string, listener: (event?: unknown) => void) => void
    removeEventListener?: (type: string, listener: (event?: unknown) => void) => void
  }
  location?: { reload(): void }
  sessionStorage?: { getItem(key: string): string | null; setItem(key: string, value: string): void }
  addEventListener?: (type: string, listener: (event: unknown) => void) => void
  removeEventListener?: (type: string, listener: (event: unknown) => void) => void
}

export interface NotifyReadyOptions {
  globals?: PlatformGlobals & { window?: UpdaterWindowLike }
  bridge?: NativeUpdaterBridge
  force?: boolean
}

export interface NotifyReadyResult {
  ok: boolean
  host: PlatformKind
  unregisteredWorkers: number
}

let bootReadyNotified = false

export function resetBootReadyStateForTests(): void {
  bootReadyNotified = false
}

async function unregisterAllServiceWorkers(win?: UpdaterWindowLike): Promise<number> {
  const sw = win?.navigator?.serviceWorker
  if (!sw?.getRegistrations) return 0
  try {
    const registrations = await sw.getRegistrations()
    let count = 0
    for (const reg of registrations) {
      const ok = await reg.unregister?.()
      if (ok !== false) count += 1
    }
    return count
  } catch {
    return 0
  }
}

function sendWebViewIpc(ipc: UpdaterWindowLike['__kxed_ipc__'], payload: Record<string, unknown>): boolean {
  if (!ipc) return false
  if (typeof ipc.send === 'function') {
    ipc.send(payload)
    return true
  }
  if (typeof ipc.postMessage === 'function') {
    ipc.postMessage(payload)
    return true
  }
  return false
}

/** 统一向宿主壳报告前端启动健康（confirm A/B 激活槽），并在原生壳内主动注销任何残留 Service Worker。 */
export async function notifyReady(options: NotifyReadyOptions = {}): Promise<NotifyReadyResult> {
  const win = options.globals?.window ?? (typeof window !== 'undefined' ? (window as unknown as UpdaterWindowLike) : undefined)
  const info = detectPlatform(options.globals ?? (win ? { window: win as never } : undefined))

  let unregisteredWorkers = 0
  if (info.isNative) {
    unregisteredWorkers = await unregisterAllServiceWorkers(win)
  }

  if (bootReadyNotified && !options.force) {
    return { ok: true, host: info.kind, unregisteredWorkers }
  }

  let ok = false
  if (options.bridge?.notifyReady) {
    await options.bridge.notifyReady()
    ok = true
  } else if (win?.__KXED_UPDATER__?.notifyReady) {
    await win.__KXED_UPDATER__.notifyReady()
    ok = true
  } else if (info.kind === 'tauri') {
    const invoke = win?.__TAURI__?.core?.invoke ?? win?.__TAURI_INTERNALS__?.invoke
    if (invoke) {
      await invoke('kxed_updater_notify_ready', {})
      ok = true
    }
  } else if (info.kind === 'capacitor') {
    const capUpdater = win?.Capacitor?.Plugins?.KxedUpdater
    if (capUpdater?.notifyReady) {
      await capUpdater.notifyReady()
      ok = true
    }
  } else if (info.kind === 'webview') {
    ok = sendWebViewIpc(win?.__kxed_ipc__, {
      type: 'ota_notify_ready',
      callId: `ota-ready-${Date.now().toString(36)}`,
    })
  } else {
    ok = true
  }

  if (ok) bootReadyNotified = true
  return { ok, host: info.kind, unregisteredWorkers }
}
