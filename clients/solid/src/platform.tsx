import { createContext, createRoot, createSignal, getOwner, onCleanup, useContext, type Accessor } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { flushWrite } from './reactivity.js'
import {
  createDocumentVisibilitySource,
  detectDisplayMode,
  detectOs,
  detectPlatform,
  readCssSafeArea,
  resolvePlatformGlobals,
  subscribeDisplayMode,
  type DisplayMode,
  type DisplayModeListener,
  type LowMemoryEvent,
  type LowMemoryListener,
  type MediaQueryListLike,
  type OnlineListener,
  type PlatformDocumentLike,
  type PlatformGlobals,
  type PlatformInfo,
  type PlatformKind,
  type PlatformOs,
  type PlatformWindowLike,
  type SafeAreaInsets,
  type VisibilityListener,
  type VisibilitySource,
} from './platform_detect.js'

export {
  createDocumentVisibilitySource,
  detectDisplayMode,
  detectOs,
  detectPlatform,
  subscribeDisplayMode,
  type DisplayMode,
  type DisplayModeListener,
  type LowMemoryEvent,
  type LowMemoryListener,
  type MediaQueryListLike,
  type OnlineListener,
  type PlatformDocumentLike,
  type PlatformGlobals,
  type PlatformInfo,
  type PlatformKind,
  type PlatformOs,
  type PlatformWindowLike,
  type SafeAreaInsets,
  type VisibilityListener,
  type VisibilitySource,
}

export interface PlatformAdapter {
  readonly info: PlatformInfo
  readonly displayMode: Accessor<DisplayMode>
  readonly safeArea: Accessor<SafeAreaInsets>
  readonly hidden: Accessor<boolean>
  readonly online: Accessor<boolean>
  readonly lowMemory: Accessor<LowMemoryEvent | null>
  readonly visibility: VisibilitySource
  updateSafeArea(insets: Partial<SafeAreaInsets>): void
  emitLowMemory(source?: LowMemoryEvent['source'], detail?: unknown): void
  onLowMemory(listener: LowMemoryListener): () => void
  dispose(): void
}

export interface PlatformAdapterOptions {
  globals?: PlatformGlobals
  visibility?: VisibilitySource
  initialSafeArea?: Partial<SafeAreaInsets>
}

const ZERO_INSETS: SafeAreaInsets = { top: 0, right: 0, bottom: 0, left: 0 }

/** 创建统一平台适配器，提供宿主识别、安全区、前后台切换、网络可见性与低内存告警。 */
export function createPlatformAdapter(options: PlatformAdapterOptions = {}): PlatformAdapter {
  const globals = resolvePlatformGlobals(options.globals)
  const info = detectPlatform(globals)
  const visibility = options.visibility ?? createDocumentVisibilitySource(globals)
  const lowMemoryListeners = new Set<LowMemoryListener>()
  let disposeRoot = () => {}
  let disposed = false

  const initialOnline = globals.window?.navigator?.onLine ?? true
  const initialCssSafeArea = readCssSafeArea(globals)

  return createRoot((dispose) => {
    disposeRoot = dispose
    const [displayMode, setDisplayMode] = createSignal<DisplayMode>(info.displayMode)
    const [safeArea, setSafeArea] = createSignal<SafeAreaInsets>({
      ...ZERO_INSETS,
      ...initialCssSafeArea,
      ...options.initialSafeArea,
    })
    const [hidden, setHidden] = createSignal<boolean>(visibility.isHidden())
    const [online, setOnline] = createSignal<boolean>(initialOnline)
    const [lowMemory, setLowMemory] = createSignal<LowMemoryEvent | null>(null)

    const unsubVisibility = visibility.subscribe((nextHidden) => {
      flushWrite(() => setHidden(nextHidden))
    })
    const unsubDisplayMode = subscribeDisplayMode(globals, (nextMode) => {
      flushWrite(() => setDisplayMode(nextMode))
    })

    const win = globals.window
    const onOnline = () => flushWrite(() => setOnline(true))
    const onOffline = () => flushWrite(() => setOnline(false))
    const onNativeLowMemory = (event?: unknown) => {
      emitLowMemory(info.isNative ? 'native' : 'browser', event)
    }

    win?.addEventListener?.('online', onOnline)
    win?.addEventListener?.('offline', onOffline)
    win?.addEventListener?.('lowmemory', onNativeLowMemory)
    win?.addEventListener?.('kxed:lowmemory', onNativeLowMemory)

    const emitLowMemory = (source: LowMemoryEvent['source'] = 'manual', detail?: unknown) => {
      if (disposed) return
      const payload: LowMemoryEvent = { timestamp: Date.now(), source, detail }
      flushWrite(() => setLowMemory(payload))
      for (const listener of lowMemoryListeners) {
        listener(payload)
      }
    }

    return {
      info,
      displayMode,
      safeArea,
      hidden,
      online,
      lowMemory,
      visibility,
      updateSafeArea(insets: Partial<SafeAreaInsets>) {
        if (disposed) return
        flushWrite(() => setSafeArea((prev) => ({ ...prev, ...insets })))
      },
      emitLowMemory,
      onLowMemory(listener: LowMemoryListener): () => void {
        lowMemoryListeners.add(listener)
        return () => {
          lowMemoryListeners.delete(listener)
        }
      },
      dispose() {
        if (disposed) return
        disposed = true
        unsubVisibility()
        unsubDisplayMode()
        win?.removeEventListener?.('online', onOnline)
        win?.removeEventListener?.('offline', onOffline)
        win?.removeEventListener?.('lowmemory', onNativeLowMemory)
        win?.removeEventListener?.('kxed:lowmemory', onNativeLowMemory)
        lowMemoryListeners.clear()
        disposeRoot()
      },
    }
  })
}

const PlatformContext = createContext<PlatformAdapter | null>(null)

export interface PlatformProviderProps {
  adapter?: PlatformAdapter
  options?: PlatformAdapterOptions
  children: JSX.Element
}

export function PlatformProvider(props: PlatformProviderProps): JSX.Element {
  const ownsAdapter = !props.adapter
  const adapter = props.adapter ?? createPlatformAdapter(props.options)
  if (ownsAdapter) {
    onCleanup(() => adapter.dispose())
  }
  return <PlatformContext value={adapter}>{props.children}</PlatformContext>
}

/** 获取当前 Solid 上下文注入的 PlatformAdapter；未注入时按当前作用域自动创建并绑定清理。 */
export function usePlatform(options?: PlatformAdapterOptions): PlatformAdapter {
  const existing = getOwner() ? useContext(PlatformContext) : null
  if (existing) return existing
  const adapter = createPlatformAdapter(options)
  if (getOwner()) {
    onCleanup(() => adapter.dispose())
  }
  return adapter
}
