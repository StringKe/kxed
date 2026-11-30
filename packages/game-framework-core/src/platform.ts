import { createRoot, createSignal, type Accessor } from 'solid-js'

export type PlatformKind = 'web' | 'iframe' | 'tauri' | 'capacitor' | 'unknown'

export interface SafeAreaInsets {
  top: number
  right: number
  bottom: number
  left: number
}

export type VisibilityListener = (hidden: boolean) => void

export interface VisibilitySource {
  isHidden(): boolean
  subscribe(listener: VisibilityListener): () => void
}

export interface PlatformInfo {
  kind: PlatformKind
  isEmbedded: boolean
  isDesktop: boolean
  isMobile: boolean
  supportsTouch: boolean
}

export interface PlatformDocumentLike {
  hidden?: boolean
  visibilityState?: string
  addEventListener?: (type: string, listener: () => void) => void
  removeEventListener?: (type: string, listener: () => void) => void
}

export interface PlatformWindowLike {
  self?: unknown
  top?: unknown
  ontouchstart?: unknown
  __TAURI__?: unknown
  __TAURI_INTERNALS__?: unknown
  Capacitor?: { isNativePlatform?: () => boolean; getPlatform?: () => string }
  navigator?: { userAgent?: string; maxTouchPoints?: number }
  document?: PlatformDocumentLike
}

export interface PlatformGlobals {
  window?: PlatformWindowLike
  document?: PlatformDocumentLike
}

export interface PlatformAdapter {
  readonly info: PlatformInfo
  readonly safeArea: Accessor<SafeAreaInsets>
  readonly hidden: Accessor<boolean>
  readonly visibility: VisibilitySource
  updateSafeArea(insets: Partial<SafeAreaInsets>): void
  dispose(): void
}

export interface PlatformAdapterOptions {
  globals?: PlatformGlobals
  visibility?: VisibilitySource
  initialSafeArea?: Partial<SafeAreaInsets>
}

const ZERO_INSETS: SafeAreaInsets = { top: 0, right: 0, bottom: 0, left: 0 }

function resolveGlobals(globals?: PlatformGlobals): PlatformGlobals {
  if (globals) return globals
  const root = globalThis as unknown as PlatformGlobals
  return {
    window: root.window,
    document: root.document ?? root.window?.document,
  }
}

function isMobileUserAgent(userAgent: string): boolean {
  return /android|iphone|ipad|ipod|mobile/i.test(userAgent)
}

function isIframeWindow(win: PlatformWindowLike): boolean {
  try {
    return win.self !== undefined && win.top !== undefined && win.self !== win.top
  } catch {
    return true
  }
}

/** 检测当前运行宿主环境（Web / iframe / kxed-tauri / Capacitor）。 */
export function detectPlatform(globals?: PlatformGlobals): PlatformInfo {
  const { window: win, document: doc } = resolveGlobals(globals)
  const userAgent = win?.navigator?.userAgent ?? ''
  const supportsTouch = Boolean(
    win && (win.ontouchstart !== undefined || (win.navigator?.maxTouchPoints ?? 0) > 0),
  )

  if (win && (win.__TAURI_INTERNALS__ !== undefined || win.__TAURI__ !== undefined)) {
    const mobile = isMobileUserAgent(userAgent)
    return {
      kind: 'tauri',
      isEmbedded: false,
      isDesktop: !mobile,
      isMobile: mobile,
      supportsTouch,
    }
  }

  const cap = win?.Capacitor
  if (cap && (cap.isNativePlatform?.() ?? true)) {
    const platform = cap.getPlatform?.() ?? ''
    const mobile = platform === 'ios' || platform === 'android' || isMobileUserAgent(userAgent) || platform === ''
    return {
      kind: 'capacitor',
      isEmbedded: false,
      isDesktop: !mobile,
      isMobile: mobile,
      supportsTouch: true,
    }
  }

  if (win && isIframeWindow(win)) {
    const mobile = isMobileUserAgent(userAgent)
    return {
      kind: 'iframe',
      isEmbedded: true,
      isDesktop: !mobile,
      isMobile: mobile,
      supportsTouch,
    }
  }

  if (win || doc) {
    const mobile = isMobileUserAgent(userAgent)
    return {
      kind: 'web',
      isEmbedded: false,
      isDesktop: !mobile,
      isMobile: mobile,
      supportsTouch,
    }
  }

  return {
    kind: 'unknown',
    isEmbedded: false,
    isDesktop: false,
    isMobile: false,
    supportsTouch: false,
  }
}

/** 创建基于全局 document 的可见性源；无 DOM 环境时安全降级为始终可见。 */
export function createDocumentVisibilitySource(globals?: PlatformGlobals): VisibilitySource {
  const { document: doc } = resolveGlobals(globals)
  const readHidden = (): boolean => {
    if (!doc) return false
    if (typeof doc.hidden === 'boolean') return doc.hidden
    return doc.visibilityState === 'hidden'
  }
  return {
    isHidden: readHidden,
    subscribe(listener: VisibilityListener): () => void {
      if (!doc?.addEventListener || !doc?.removeEventListener) {
        return () => {}
      }
      const handler = () => listener(readHidden())
      doc.addEventListener('visibilitychange', handler)
      return () => doc.removeEventListener?.('visibilitychange', handler)
    },
  }
}

/** 创建统一平台适配器，提供环境信息、安全区与可见性响应式信号。 */
export function createPlatformAdapter(options: PlatformAdapterOptions = {}): PlatformAdapter {
  const info = detectPlatform(options.globals)
  const visibility = options.visibility ?? createDocumentVisibilitySource(options.globals)
  let disposeRoot = () => {}

  const adapter = createRoot((dispose) => {
    disposeRoot = dispose
    const [safeArea, setSafeArea] = createSignal<SafeAreaInsets>({
      ...ZERO_INSETS,
      ...options.initialSafeArea,
    })
    const [hidden, setHidden] = createSignal<boolean>(visibility.isHidden())
    const unsubVisibility = visibility.subscribe((nextHidden) => {
      setHidden(nextHidden)
    })

    return {
      info,
      safeArea,
      hidden,
      visibility,
      updateSafeArea(insets: Partial<SafeAreaInsets>) {
        setSafeArea((prev) => ({ ...prev, ...insets }))
      },
      dispose() {
        unsubVisibility()
        disposeRoot()
      },
    }
  })

  return adapter
}
