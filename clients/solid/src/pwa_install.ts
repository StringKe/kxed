import { createRoot, createSignal, getOwner, onCleanup, type Accessor } from 'solid-js'
import {
  detectPlatform,
  resolvePlatformGlobals,
  subscribeDisplayMode,
  type DisplayMode,
  type PlatformGlobals,
  type PlatformOs,
} from './platform_detect.js'
import { flushWrite } from './reactivity.js'

export interface BeforeInstallPromptEventLike {
  readonly platforms?: readonly string[]
  readonly userChoice: Promise<{ outcome: 'accepted' | 'dismissed'; platform: string }>
  preventDefault(): void
  prompt(): Promise<void>
}

export type PwaInstallOutcome = 'accepted' | 'dismissed' | 'unavailable'

export interface UsePwaInstallOptions {
  globals?: PlatformGlobals
  onInstalled?: () => void
}

export interface PwaInstallState {
  readonly canInstall: Accessor<boolean>
  readonly installed: Accessor<boolean>
  readonly displayMode: Accessor<DisplayMode>
  readonly os: PlatformOs
  readonly outcome: Accessor<'accepted' | 'dismissed' | null>
  promptInstall(): Promise<PwaInstallOutcome>
  dispose(): void
}

function isBeforeInstallPromptEvent(event: unknown): event is BeforeInstallPromptEventLike {
  if (!event || typeof event !== 'object') return false
  const candidate = event as Record<string, unknown>
  return (
    typeof candidate.preventDefault === 'function' &&
    typeof candidate.prompt === 'function' &&
    candidate.userChoice !== undefined
  )
}

/** 捕获并管理 PWA `beforeinstallprompt` 与 `appinstalled` 生命周期，并联动动态 `display-mode` 状态。 */
export function usePwaInstall(options: UsePwaInstallOptions = {}): PwaInstallState {
  const globals = resolvePlatformGlobals(options.globals)
  const initialInfo = detectPlatform(globals)
  const win = globals.window

  let deferredPrompt: BeforeInstallPromptEventLike | null = null
  let disposeRoot = () => {}
  let disposed = false

  const state = createRoot((rootDispose) => {
    disposeRoot = rootDispose
    const [canInstall, setCanInstall] = createSignal(false)
    const [installed, setInstalled] = createSignal(initialInfo.isPwa)
    const [displayMode, setDisplayMode] = createSignal<DisplayMode>(initialInfo.displayMode)
    const [outcome, setOutcome] = createSignal<'accepted' | 'dismissed' | null>(null)

    const onBeforeInstallPrompt = (event: unknown) => {
      if (disposed || !isBeforeInstallPromptEvent(event)) return
      event.preventDefault()
      deferredPrompt = event
      flushWrite(() => {
        setCanInstall(true)
      })
    }

    const onAppInstalled = () => {
      if (disposed) return
      deferredPrompt = null
      flushWrite(() => {
        setCanInstall(false)
        setInstalled(true)
      })
      options.onInstalled?.()
    }

    const unsubDisplayMode = subscribeDisplayMode(globals, (nextMode) => {
      if (disposed) return
      flushWrite(() => {
        setDisplayMode(nextMode)
        if (nextMode !== 'browser') {
          deferredPrompt = null
          setCanInstall(false)
          setInstalled(true)
        }
      })
    })

    win?.addEventListener?.('beforeinstallprompt', onBeforeInstallPrompt)
    win?.addEventListener?.('appinstalled', onAppInstalled)

    const promptInstall = async (): Promise<PwaInstallOutcome> => {
      if (disposed || !deferredPrompt) return 'unavailable'
      const current = deferredPrompt
      deferredPrompt = null
      flushWrite(() => {
        setCanInstall(false)
      })
      await current.prompt()
      const choice = await current.userChoice
      const nextOutcome = choice?.outcome === 'accepted' ? 'accepted' : 'dismissed'
      flushWrite(() => {
        setOutcome(nextOutcome)
        if (nextOutcome === 'accepted') {
          setInstalled(true)
        }
      })
      return nextOutcome
    }

    const dispose = () => {
      if (disposed) return
      disposed = true
      deferredPrompt = null
      unsubDisplayMode()
      win?.removeEventListener?.('beforeinstallprompt', onBeforeInstallPrompt)
      win?.removeEventListener?.('appinstalled', onAppInstalled)
      disposeRoot()
    }

    return {
      canInstall,
      installed,
      displayMode,
      os: initialInfo.os,
      outcome,
      promptInstall,
      dispose,
    }
  })

  if (getOwner()) {
    onCleanup(() => state.dispose())
  }

  return state
}
