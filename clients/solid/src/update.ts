import { createRoot, createSignal, getOwner, onCleanup, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'
import {
  notifyReady,
  resetBootReadyStateForTests,
  type AvailableUpdateInfo,
  type NativeUpdaterBridge,
  type NotifyReadyOptions,
  type NotifyReadyResult,
  type ServiceWorkerLike,
  type ServiceWorkerRegistrationLike,
  type UpdateKind,
  type UpdateStatus,
  type UpdaterWindowLike,
} from './notify_ready.js'
import { detectPlatform, resolvePlatformGlobals, type PlatformGlobals } from './platform_detect.js'
import { createSwUpdateWatcher } from './sw_update_watcher.js'

export {
  notifyReady,
  resetBootReadyStateForTests,
  type AvailableUpdateInfo,
  type NativeUpdaterBridge,
  type NotifyReadyOptions,
  type NotifyReadyResult,
  type ServiceWorkerLike,
  type ServiceWorkerRegistrationLike,
  type UpdateKind,
  type UpdateStatus,
  type UpdaterWindowLike,
}

export interface UseAppUpdateOptions {
  globals?: PlatformGlobals & { window?: UpdaterWindowLike }
  bridge?: NativeUpdaterBridge
  autoReloadOnPreloadError?: boolean
  preloadReloadGuardKey?: string
  onBeforeReload?: () => void
  /** 是否自动订阅 Service Worker 的 `updatefound` 与 `installing.statechange`（默认 `true`）。 */
  autoWatchServiceWorker?: boolean
  /** 页面从后台切回前台时自动触发 `registration.update()`（默认 `true`）。 */
  checkOnVisibilityChange?: boolean
  /** 定时触发 `registration.update()` 的周期毫秒数；`<= 0` 或未设置时关闭定时轮询。 */
  checkIntervalMs?: number
}

export interface AppUpdateState {
  readonly status: Accessor<UpdateStatus>
  readonly updateInfo: Accessor<AvailableUpdateInfo | null>
  readonly progress: Accessor<number>
  readonly error: Accessor<unknown>
  readonly preloadError: Accessor<boolean>
  checkForUpdate(): Promise<AvailableUpdateInfo | null>
  applyUpdate(): Promise<void>
  notifyReady(force?: boolean): Promise<NotifyReadyResult>
  reportUpgradeRequired(detail?: Partial<AvailableUpdateInfo>): void
  dismiss(): void
  dispose(): void
}

const DEFAULT_PRELOAD_GUARD_KEY = 'kxed:preload_reload_ts'

/** 统一热更钩子：聚合原生壳 A/B 槽/底座升级、PWA SW waiting 自动侦测激活、426 升级门控与 vite:preloadError 软刷新恢复。 */
export function useAppUpdate(options: UseAppUpdateOptions = {}): AppUpdateState {
  const resolved = resolvePlatformGlobals(options.globals)
  const win = options.globals?.window ?? (resolved.window as unknown as UpdaterWindowLike | undefined)
  const doc = options.globals?.document ?? resolved.document
  const info = detectPlatform(options.globals ?? (win ? { window: win as never, document: doc } : undefined))
  const bridge = options.bridge ?? win?.__KXED_UPDATER__ ?? win?.Capacitor?.Plugins?.KxedUpdater
  const guardKey = options.preloadReloadGuardKey ?? DEFAULT_PRELOAD_GUARD_KEY

  let disposeRoot = () => {}
  let waitingWorker: ServiceWorkerLike | null = null
  let disposed = false

  const state = createRoot((rootDispose) => {
    disposeRoot = rootDispose
    const [status, setStatus] = createSignal<UpdateStatus>('idle')
    const [updateInfo, setUpdateInfo] = createSignal<AvailableUpdateInfo | null>(null)
    const [progress, setProgress] = createSignal(0)
    const [error, setError] = createSignal<unknown>(null)
    const [preloadError, setPreloadError] = createSignal(false)

    const triggerReload = () => {
      options.onBeforeReload?.()
      win?.location?.reload()
    }

    const markSwWaiting = (worker: ServiceWorkerLike): AvailableUpdateInfo => {
      waitingWorker = worker
      const next: AvailableUpdateInfo = { kind: 'sw-waiting' }
      flushWrite(() => {
        setUpdateInfo(next)
        setStatus('ready')
      })
      return next
    }

    const swWatcher = !info.isNative
      ? createSwUpdateWatcher({
          win,
          doc,
          checkOnVisibilityChange: options.checkOnVisibilityChange !== false,
          checkIntervalMs: options.checkIntervalMs ?? 0,
          onWaiting: (worker) => {
            markSwWaiting(worker)
          },
        })
      : null

    const handlePreloadError = (event: unknown) => {
      if (disposed) return
      const maybePrevent = (event as { preventDefault?: () => void })?.preventDefault
      maybePrevent?.()
      flushWrite(() => {
        setPreloadError(true)
        setUpdateInfo({ kind: 'preload-error', mandatory: true })
        setStatus('ready')
      })

      if (options.autoReloadOnPreloadError !== false) {
        try {
          const lastStr = win?.sessionStorage?.getItem(guardKey)
          const now = Date.now()
          const last = lastStr ? Number(lastStr) : 0
          if (!last || now - last > 15_000) {
            win?.sessionStorage?.setItem(guardKey, String(now))
            triggerReload()
          }
        } catch {
          // 无法记录刷新时间就无法防循环，宁可不刷新。
        }
      }
    }

    const handleControllerChange = () => {
      if (!disposed && status() === 'downloading') {
        triggerReload()
      }
    }

    win?.addEventListener?.('vite:preloadError', handlePreloadError)
    win?.navigator?.serviceWorker?.addEventListener?.('controllerchange', handleControllerChange)

    if (swWatcher && options.autoWatchServiceWorker !== false) {
      void swWatcher.inspect(false).catch(() => {})
    }

    const checkForUpdate = async (): Promise<AvailableUpdateInfo | null> => {
      if (disposed) return null
      flushWrite(() => {
        setStatus('checking')
        setError(null)
      })
      try {
        if (bridge?.checkForUpdate) {
          const result = await bridge.checkForUpdate()
          if (result && result.kind !== 'none') {
            flushWrite(() => {
              setUpdateInfo(result)
              setStatus('ready')
            })
            return result
          }
          flushWrite(() => {
            setUpdateInfo(null)
            setStatus('idle')
          })
          return null
        }

        if (info.kind === 'tauri') {
          const invoke = win?.__TAURI__?.core?.invoke ?? win?.__TAURI_INTERNALS__?.invoke
          if (invoke) {
            const result = (await invoke('kxed_updater_check', {})) as AvailableUpdateInfo | null
            if (result && result.kind !== 'none') {
              flushWrite(() => {
                setUpdateInfo(result)
                setStatus('ready')
              })
              return result
            }
          }
        }

        if (swWatcher) {
          const worker = await swWatcher.inspect(true)
          if (worker) {
            return markSwWaiting(worker)
          }
        }

        flushWrite(() => {
          setUpdateInfo(null)
          setStatus('idle')
        })
        return null
      } catch (err) {
        flushWrite(() => {
          setError(err)
          setStatus('error')
        })
        return null
      }
    }

    const applyUpdate = async (): Promise<void> => {
      const current = updateInfo()
      if (!current || current.kind === 'none') return
      flushWrite(() => setError(null))

      if (current.kind === 'preload-error') {
        triggerReload()
        return
      }

      if (current.kind === 'sw-waiting' && waitingWorker) {
        flushWrite(() => setStatus('downloading'))
        waitingWorker.postMessage({ type: 'SKIP_WAITING' })
        return
      }

      flushWrite(() => {
        setStatus('downloading')
        setProgress(0)
      })
      try {
        if (bridge?.applyUpdate) {
          await bridge.applyUpdate()
          flushWrite(() => {
            setProgress(100)
            setStatus('idle')
          })
          return
        }
        if (info.kind === 'tauri') {
          const invoke = win?.__TAURI__?.core?.invoke ?? win?.__TAURI_INTERNALS__?.invoke
          if (invoke) {
            await invoke('kxed_updater_apply', {})
            flushWrite(() => {
              setProgress(100)
              setStatus('idle')
            })
            return
          }
        }
        triggerReload()
      } catch (err) {
        flushWrite(() => {
          setError(err)
          setStatus('error')
        })
      }
    }

    const reportUpgradeRequired = (detail: Partial<AvailableUpdateInfo> = {}) => {
      flushWrite(() => {
        setUpdateInfo({
          kind: info.isNative ? 'native-runtime' : 'sw-waiting',
          mandatory: true,
          ...detail,
        })
        setStatus('available')
      })
    }

    const dismiss = () => {
      if (updateInfo()?.mandatory) return
      flushWrite(() => {
        setUpdateInfo(null)
        setStatus('idle')
      })
    }

    const dispose = () => {
      if (disposed) return
      disposed = true
      swWatcher?.dispose()
      win?.removeEventListener?.('vite:preloadError', handlePreloadError)
      win?.navigator?.serviceWorker?.removeEventListener?.('controllerchange', handleControllerChange)
      disposeRoot()
    }

    return {
      status,
      updateInfo,
      progress,
      error,
      preloadError,
      checkForUpdate,
      applyUpdate,
      notifyReady: (force?: boolean) => notifyReady({ globals: options.globals, bridge, force }),
      reportUpgradeRequired,
      dismiss,
      dispose,
    }
  })

  if (getOwner()) {
    onCleanup(() => state.dispose())
  }

  return state
}
