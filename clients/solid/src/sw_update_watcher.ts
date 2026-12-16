import type {
  ServiceWorkerLike,
  ServiceWorkerRegistrationLike,
  UpdaterWindowLike,
} from './notify_ready.js'
import type { PlatformDocumentLike } from './platform_detect.js'

export interface SwUpdateWatcherOptions {
  win?: UpdaterWindowLike
  doc?: PlatformDocumentLike
  checkOnVisibilityChange: boolean
  checkIntervalMs: number
  onWaiting: (worker: ServiceWorkerLike) => void
}

export interface SwUpdateWatcher {
  inspect(triggerUpdate: boolean): Promise<ServiceWorkerLike | null>
  dispose(): void
}

/** 追踪所有 Service Worker 注册的 updatefound / installing.statechange，并支持切前台与定时触发 reg.update()。 */
export function createSwUpdateWatcher(options: SwUpdateWatcherOptions): SwUpdateWatcher {
  const sw = options.win?.navigator?.serviceWorker
  const doc = options.doc ?? options.win?.document
  const trackedRegs = new Map<ServiceWorkerRegistrationLike, () => void>()
  const trackedWorkers = new Map<ServiceWorkerLike, () => void>()
  let disposed = false
  let timer: ReturnType<typeof setInterval> | null = null

  const notifyWaiting = (worker: ServiceWorkerLike) => {
    if (disposed) return
    options.onWaiting(worker)
  }

  const trackInstalling = (worker: ServiceWorkerLike) => {
    if (disposed || trackedWorkers.has(worker)) return
    const checkState = () => {
      if (disposed) return
      if (worker.state === 'installed' && sw?.controller) {
        notifyWaiting(worker)
      }
    }
    if (worker.state === 'installed' && sw?.controller) {
      notifyWaiting(worker)
      return
    }
    worker.addEventListener?.('statechange', checkState)
    trackedWorkers.set(worker, () => {
      worker.removeEventListener?.('statechange', checkState)
    })
  }

  const attachRegistration = (reg: ServiceWorkerRegistrationLike): ServiceWorkerLike | null => {
    if (disposed) return null
    if (!trackedRegs.has(reg)) {
      const onUpdateFound = () => {
        if (reg.installing) {
          trackInstalling(reg.installing)
        }
      }
      reg.addEventListener?.('updatefound', onUpdateFound)
      trackedRegs.set(reg, () => {
        reg.removeEventListener?.('updatefound', onUpdateFound)
      })
    }
    if (reg.waiting) {
      notifyWaiting(reg.waiting)
      return reg.waiting
    }
    if (reg.installing) {
      trackInstalling(reg.installing)
    }
    return null
  }

  const inspect = async (triggerUpdate: boolean): Promise<ServiceWorkerLike | null> => {
    if (disposed || !sw?.getRegistrations) return null
    const regs = await sw.getRegistrations()
    let waiting: ServiceWorkerLike | null = null
    for (const reg of regs) {
      const found = attachRegistration(reg)
      if (found && !waiting) waiting = found
      if (triggerUpdate && typeof reg.update === 'function') {
        try {
          await reg.update()
        } catch {
          // 离线或瞬时网络失败时不中断其余注册检查
        }
        const after = attachRegistration(reg)
        if (after && !waiting) waiting = after
      }
    }
    return waiting
  }

  const onVisibilityChange = () => {
    if (disposed) return
    const isHidden = typeof doc?.hidden === 'boolean' ? doc.hidden : doc?.visibilityState === 'hidden'
    if (!isHidden) {
      void inspect(true)
    }
  }

  if (options.checkOnVisibilityChange && doc?.addEventListener) {
    doc.addEventListener('visibilitychange', onVisibilityChange)
  }
  if (options.checkIntervalMs > 0) {
    timer = setInterval(() => {
      void inspect(true)
    }, options.checkIntervalMs)
  }

  return {
    inspect,
    dispose() {
      if (disposed) return
      disposed = true
      if (timer !== null) {
        clearInterval(timer)
        timer = null
      }
      if (options.checkOnVisibilityChange && doc?.removeEventListener) {
        doc.removeEventListener('visibilitychange', onVisibilityChange)
      }
      for (const cleanup of trackedRegs.values()) cleanup()
      trackedRegs.clear()
      for (const cleanup of trackedWorkers.values()) cleanup()
      trackedWorkers.clear()
    },
  }
}
