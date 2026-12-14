export type PlatformKind = 'web' | 'pwa' | 'iframe' | 'tauri' | 'capacitor' | 'webview' | 'unknown'

export interface SafeAreaInsets {
  top: number
  right: number
  bottom: number
  left: number
}

export type VisibilityListener = (hidden: boolean) => void
export type OnlineListener = (online: boolean) => void
export type LowMemoryListener = (event: LowMemoryEvent) => void

export interface LowMemoryEvent {
  timestamp: number
  source: 'native' | 'browser' | 'manual'
  detail?: unknown
}

export interface VisibilitySource {
  isHidden(): boolean
  subscribe(listener: VisibilityListener): () => void
}

export interface PlatformInfo {
  kind: PlatformKind
  isNative: boolean
  isPwa: boolean
  isEmbedded: boolean
  isDesktop: boolean
  isMobile: boolean
  supportsTouch: boolean
}

export interface PlatformDocumentLike {
  hidden?: boolean
  visibilityState?: string
  documentElement?: {
    style?: unknown
  }
  addEventListener?: (type: string, listener: (event?: unknown) => void) => void
  removeEventListener?: (type: string, listener: (event?: unknown) => void) => void
}

export interface PlatformWindowLike {
  self?: unknown
  top?: unknown
  ontouchstart?: unknown
  __TAURI__?: unknown
  __TAURI_INTERNALS__?: unknown
  __kxed_ipc__?: unknown
  __KXED_WEBVIEW__?: unknown
  Capacitor?: { isNativePlatform?: () => boolean; getPlatform?: () => string; Plugins?: Record<string, unknown> }
  navigator?: { userAgent?: string; maxTouchPoints?: number; standalone?: boolean; onLine?: boolean; serviceWorker?: unknown }
  matchMedia?: (query: string) => { matches: boolean; addEventListener?: (type: string, fn: () => void) => void; removeEventListener?: (type: string, fn: () => void) => void }
  getComputedStyle?: (el: unknown) => { getPropertyValue(prop: string): string }
  addEventListener?: (type: string, listener: (event?: unknown) => void) => void
  removeEventListener?: (type: string, listener: (event?: unknown) => void) => void
  document?: PlatformDocumentLike
}

export interface PlatformGlobals {
  window?: PlatformWindowLike
  document?: PlatformDocumentLike
}

export function resolvePlatformGlobals(globals?: PlatformGlobals): PlatformGlobals {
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

function isPwaStandalone(win: PlatformWindowLike): boolean {
  if (win.navigator?.standalone === true) return true
  try {
    return Boolean(win.matchMedia?.('(display-mode: standalone)')?.matches)
  } catch {
    return false
  }
}

function parseCssPixels(raw: string | undefined): number | undefined {
  if (!raw) return undefined
  const parsed = Number.parseFloat(raw)
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined
}

export function readCssSafeArea(globals: PlatformGlobals): Partial<SafeAreaInsets> {
  const { window: win, document: doc } = globals
  if (!win?.getComputedStyle || !doc?.documentElement) return {}
  try {
    const style = win.getComputedStyle(doc.documentElement)
    const top = parseCssPixels(style.getPropertyValue('--kxed-safe-area-top'))
    const right = parseCssPixels(style.getPropertyValue('--kxed-safe-area-right'))
    const bottom = parseCssPixels(style.getPropertyValue('--kxed-safe-area-bottom'))
    const left = parseCssPixels(style.getPropertyValue('--kxed-safe-area-left'))
    return {
      ...(top !== undefined ? { top } : {}),
      ...(right !== undefined ? { right } : {}),
      ...(bottom !== undefined ? { bottom } : {}),
      ...(left !== undefined ? { left } : {}),
    }
  } catch {
    return {}
  }
}

/** 探测当前运行宿主环境（Web / PWA / iframe / Tauri / CapacitorJS / 自研 WebView）。 */
export function detectPlatform(globals?: PlatformGlobals): PlatformInfo {
  const { window: win, document: doc } = resolvePlatformGlobals(globals)
  const userAgent = win?.navigator?.userAgent ?? ''
  const supportsTouch = Boolean(
    win && (win.ontouchstart !== undefined || (win.navigator?.maxTouchPoints ?? 0) > 0),
  )

  if (win && (win.__TAURI_INTERNALS__ !== undefined || win.__TAURI__ !== undefined)) {
    const mobile = isMobileUserAgent(userAgent)
    return { kind: 'tauri', isNative: true, isPwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  const cap = win?.Capacitor
  if (cap && (cap.isNativePlatform?.() ?? true)) {
    const platform = cap.getPlatform?.() ?? ''
    const mobile = platform === 'ios' || platform === 'android' || isMobileUserAgent(userAgent) || platform === ''
    return { kind: 'capacitor', isNative: true, isPwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch: true }
  }

  if (win && (win.__kxed_ipc__ !== undefined || win.__KXED_WEBVIEW__ !== undefined)) {
    const mobile = isMobileUserAgent(userAgent)
    return { kind: 'webview', isNative: true, isPwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if (win && isIframeWindow(win)) {
    const mobile = isMobileUserAgent(userAgent)
    return { kind: 'iframe', isNative: false, isPwa: false, isEmbedded: true, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if (win && isPwaStandalone(win)) {
    const mobile = isMobileUserAgent(userAgent)
    return { kind: 'pwa', isNative: false, isPwa: true, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if (win || doc) {
    const mobile = isMobileUserAgent(userAgent)
    return { kind: 'web', isNative: false, isPwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  return { kind: 'unknown', isNative: false, isPwa: false, isEmbedded: false, isDesktop: false, isMobile: false, supportsTouch: false }
}

/** 创建基于全局 document 的可见性源；无 DOM/SSR 环境时安全降级为始终可见。 */
export function createDocumentVisibilitySource(globals?: PlatformGlobals): VisibilitySource {
  const { document: doc } = resolvePlatformGlobals(globals)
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
