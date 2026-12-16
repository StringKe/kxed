export type PlatformKind = 'web' | 'pwa' | 'iframe' | 'tauri' | 'capacitor' | 'webview' | 'unknown'
export type PlatformOs = 'ios' | 'android' | 'macos' | 'windows' | 'linux' | 'unknown'
export type DisplayMode = 'browser' | 'standalone' | 'minimal-ui' | 'fullscreen' | 'window-controls-overlay' | 'twa'

export interface SafeAreaInsets {
  top: number
  right: number
  bottom: number
  left: number
}

export type VisibilityListener = (hidden: boolean) => void
export type OnlineListener = (online: boolean) => void
export type DisplayModeListener = (mode: DisplayMode) => void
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
  os: PlatformOs
  displayMode: DisplayMode
  isNative: boolean
  isPwa: boolean
  isTwa: boolean
  isEmbedded: boolean
  isDesktop: boolean
  isMobile: boolean
  supportsTouch: boolean
}

export interface MediaQueryListLike {
  matches: boolean
  addEventListener?: (type: string, fn: () => void) => void
  removeEventListener?: (type: string, fn: () => void) => void
  addListener?: (fn: () => void) => void
  removeListener?: (fn: () => void) => void
}

export interface PlatformDocumentLike {
  hidden?: boolean
  visibilityState?: string
  referrer?: string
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
  matchMedia?: (query: string) => MediaQueryListLike
  getComputedStyle?: (el: unknown) => { getPropertyValue(prop: string): string }
  addEventListener?: (type: string, listener: (event?: unknown) => void) => void
  removeEventListener?: (type: string, listener: (event?: unknown) => void) => void
  document?: PlatformDocumentLike
}

export interface PlatformGlobals {
  window?: PlatformWindowLike
  document?: PlatformDocumentLike
}

const DISPLAY_MODE_QUERIES: ReadonlyArray<{ mode: DisplayMode; query: string }> = [
  { mode: 'window-controls-overlay', query: '(display-mode: window-controls-overlay)' },
  { mode: 'fullscreen', query: '(display-mode: fullscreen)' },
  { mode: 'standalone', query: '(display-mode: standalone)' },
  { mode: 'minimal-ui', query: '(display-mode: minimal-ui)' },
]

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

/** 根据 UA、Capacitor 宿主标记与触控点数识别操作系统家族（含 iPadOS 桌面模式识别）。 */
export function detectOs(win?: PlatformWindowLike): PlatformOs {
  const capPlatform = win?.Capacitor?.getPlatform?.()?.toLowerCase()
  if (capPlatform === 'ios') return 'ios'
  if (capPlatform === 'android') return 'android'

  const ua = win?.navigator?.userAgent ?? ''
  if (!ua) return 'unknown'
  if (/iphone|ipad|ipod/i.test(ua)) return 'ios'
  if (/macintosh/i.test(ua) && (win?.navigator?.maxTouchPoints ?? 0) > 1) return 'ios'
  if (/android/i.test(ua)) return 'android'
  if (/macintosh|mac os x|darwin/i.test(ua)) return 'macos'
  if (/windows|win32|win64/i.test(ua)) return 'windows'
  if (/linux|x11|cros/i.test(ua)) return 'linux'
  return 'unknown'
}

/** 识别当前展示模式（TWA / standalone / minimal-ui / fullscreen / window-controls-overlay / browser）。 */
export function detectDisplayMode(globals?: PlatformGlobals): DisplayMode {
  const { window: win, document: doc } = resolvePlatformGlobals(globals)
  const referrer = doc?.referrer ?? win?.document?.referrer ?? ''
  if (referrer.startsWith('android-app://')) return 'twa'
  if (win?.navigator?.standalone === true) return 'standalone'
  if (win?.matchMedia) {
    for (const item of DISPLAY_MODE_QUERIES) {
      try {
        if (win.matchMedia(item.query)?.matches) {
          return item.mode
        }
      } catch {
        // 忽略宿主不支持的媒体查询
      }
    }
  }
  return 'browser'
}

/** 动态监听所有 PWA `display-mode` 媒体查询变化（含 minimal-ui 与 window-controls-overlay）。 */
export function subscribeDisplayMode(
  globals: PlatformGlobals | undefined,
  listener: DisplayModeListener,
): () => void {
  const resolved = resolvePlatformGlobals(globals)
  const win = resolved.window
  if (!win?.matchMedia) return () => {}

  let current = detectDisplayMode(resolved)
  const cleanups: Array<() => void> = []

  const onChange = () => {
    const next = detectDisplayMode(resolved)
    if (next !== current) {
      current = next
      listener(next)
    }
  }

  for (const item of DISPLAY_MODE_QUERIES) {
    try {
      const mql = win.matchMedia(item.query)
      if (!mql) continue
      if (typeof mql.addEventListener === 'function') {
        mql.addEventListener('change', onChange)
        cleanups.push(() => mql.removeEventListener?.('change', onChange))
      } else if (typeof mql.addListener === 'function') {
        mql.addListener(onChange)
        cleanups.push(() => mql.removeListener?.(onChange))
      }
    } catch {
      // 忽略不支持的媒体查询
    }
  }

  return () => {
    for (const cleanup of cleanups) cleanup()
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

/** 探测当前运行宿主环境（Web / PWA / TWA / iframe / Tauri / CapacitorJS / 自研 WebView）及 OS 与展示模式。 */
export function detectPlatform(globals?: PlatformGlobals): PlatformInfo {
  const resolved = resolvePlatformGlobals(globals)
  const { window: win, document: doc } = resolved
  const userAgent = win?.navigator?.userAgent ?? ''
  const os = detectOs(win)
  const displayMode = detectDisplayMode(resolved)
  const isTwa = displayMode === 'twa'
  const supportsTouch = Boolean(
    win && (win.ontouchstart !== undefined || (win.navigator?.maxTouchPoints ?? 0) > 0),
  )

  if (win && (win.__TAURI_INTERNALS__ !== undefined || win.__TAURI__ !== undefined)) {
    const mobile = os === 'ios' || os === 'android' || isMobileUserAgent(userAgent)
    return { kind: 'tauri', os, displayMode, isNative: true, isPwa: false, isTwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  const cap = win?.Capacitor
  if (cap && (cap.isNativePlatform?.() ?? true)) {
    const platform = cap.getPlatform?.() ?? ''
    const mobile = os === 'ios' || os === 'android' || platform === 'ios' || platform === 'android' || isMobileUserAgent(userAgent) || platform === ''
    return { kind: 'capacitor', os, displayMode, isNative: true, isPwa: false, isTwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch: true }
  }

  if (win && (win.__kxed_ipc__ !== undefined || win.__KXED_WEBVIEW__ !== undefined)) {
    const mobile = os === 'ios' || os === 'android' || isMobileUserAgent(userAgent)
    return { kind: 'webview', os, displayMode, isNative: true, isPwa: false, isTwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if (win && isIframeWindow(win)) {
    const mobile = os === 'ios' || os === 'android' || isMobileUserAgent(userAgent)
    return { kind: 'iframe', os, displayMode, isNative: false, isPwa: false, isTwa: false, isEmbedded: true, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if ((win || doc) && displayMode !== 'browser') {
    const mobile = os === 'ios' || os === 'android' || isMobileUserAgent(userAgent)
    return { kind: 'pwa', os, displayMode, isNative: false, isPwa: true, isTwa, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  if (win || doc) {
    const mobile = os === 'ios' || os === 'android' || isMobileUserAgent(userAgent)
    return { kind: 'web', os, displayMode: 'browser', isNative: false, isPwa: false, isTwa: false, isEmbedded: false, isDesktop: !mobile, isMobile: mobile, supportsTouch }
  }

  return { kind: 'unknown', os: 'unknown', displayMode: 'browser', isNative: false, isPwa: false, isTwa: false, isEmbedded: false, isDesktop: false, isMobile: false, supportsTouch: false }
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
