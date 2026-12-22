import type { SafeAreaInsets, SubAppBridge } from '@kxed/solid'
import type { GameSessionTicketOptions } from './bridge_social_types.js'
import type {
  GameDocumentLike,
  GameErrorReport,
  GameRuntimeBindings,
  GameSessionTicket,
  GameSharePayload,
  GameShareResult,
  GameWindowErrorHost,
} from './bridge_types.js'

/** 将安全区像素值写入根节点 CSS 变量 `--kxed-safe-area-{top,right,bottom,left}`。 */
export function applySafeAreaCssVars(insets: SafeAreaInsets, doc?: GameDocumentLike): void {
  const target = doc ?? (typeof document !== 'undefined' ? (document as unknown as GameDocumentLike) : undefined)
  const style = target?.documentElement?.style
  if (!style) return
  style.setProperty('--kxed-safe-area-top', `${Math.max(0, insets.top)}px`)
  style.setProperty('--kxed-safe-area-right', `${Math.max(0, insets.right)}px`)
  style.setProperty('--kxed-safe-area-bottom', `${Math.max(0, insets.bottom)}px`)
  style.setProperty('--kxed-safe-area-left', `${Math.max(0, insets.left)}px`)
}

export function normalizeErrorReport(
  error: unknown,
  meta?: Partial<Omit<GameErrorReport, 'message'>>,
): GameErrorReport {
  if (error instanceof Error) {
    return {
      source: meta?.source ?? 'manual',
      message: error.message || error.name || 'Unknown error',
      stack: meta?.stack ?? error.stack,
      filename: meta?.filename,
      lineno: meta?.lineno,
      colno: meta?.colno,
      fatal: meta?.fatal,
      meta: meta?.meta,
    }
  }
  return {
    source: meta?.source ?? 'manual',
    message: typeof error === 'string' ? error : String(error ?? 'Unknown error'),
    stack: meta?.stack,
    filename: meta?.filename,
    lineno: meta?.lineno,
    colno: meta?.colno,
    fatal: meta?.fatal,
    meta: meta?.meta,
  }
}

export function resolveShareUrl(payload: GameSharePayload | undefined, host?: GameWindowErrorHost): string | undefined {
  if (payload?.url) return payload.url
  const base = host?.location?.href
  if (!payload?.path) return base
  try {
    const resolved = base ? new URL(payload.path, base) : new URL(payload.path)
    if (payload.params) {
      for (const [k, v] of Object.entries(payload.params)) resolved.searchParams.set(k, v)
    }
    return resolved.toString()
  } catch {
    return payload.path
  }
}

function normalizeHostShareResult(raw: unknown): GameShareResult {
  // 旧版宿主无返回值或非对象时 fail-closed，避免将未知结果误判为分享成功。
  if (!raw || typeof raw !== 'object') {
    return { shared: false, method: 'none' }
  }
  const rec = raw as { ok?: unknown; shared?: unknown; method?: unknown }
  const method = typeof rec.method === 'string' ? rec.method : undefined
  if (method === 'cancelled') {
    return { shared: false, method: 'cancelled' }
  }
  if (rec.ok !== true && rec.shared !== true) {
    return { shared: false, method: 'none' }
  }
  if (method === 'failed' || method === 'none') {
    return { shared: false, method: 'none' }
  }
  if (method === 'shared' || method === 'web_share') {
    return { shared: true, method: 'web_share' }
  }
  if (method === 'copied' || method === 'clipboard') {
    return { shared: true, method: 'clipboard' }
  }
  return { shared: true, method: 'host' }
}

function isAbortError(error: unknown): boolean {
  return Boolean(error && typeof error === 'object' && (error as { name?: unknown }).name === 'AbortError')
}

export async function invokeGameShare(
  slug: string,
  subApp: SubAppBridge,
  payload: GameSharePayload | undefined,
  host?: GameWindowErrorHost,
): Promise<GameShareResult> {
  if (subApp.mode !== 'standalone') {
    try {
      const raw = await subApp.requestCapability('share.invoke', { slug, ...(payload ?? {}) })
      return normalizeHostShareResult(raw)
    } catch {
      return { shared: false, method: 'none' }
    }
  }
  const url = resolveShareUrl(payload, host)
  if (host?.navigator?.share) {
    try {
      await host.navigator.share({ title: payload?.title, text: payload?.text, url })
      return { shared: true, method: 'web_share' }
    } catch (err) {
      return { shared: false, method: isAbortError(err) ? 'cancelled' : 'none' }
    }
  }
  if (url && host?.navigator?.clipboard?.writeText) {
    try {
      await host.navigator.clipboard.writeText(url)
      return { shared: true, method: 'clipboard' }
    } catch {
      return { shared: false, method: 'none' }
    }
  }
  return { shared: false, method: 'none' }
}

export interface SessionTicketManager {
  get(opts?: GameSessionTicketOptions): Promise<GameSessionTicket | null>
  invalidate(): void
}

/** 仅驻留内存的短时会话票据管理器：按模式与周期缓存、合并并发并在切账号后失效。 */
export function createSessionTicketManager(options: {
  slug: string
  subApp: SubAppBridge
  ticketRefreshSkewMs: number
  now: () => number
}): SessionTicketManager {
  let cached: GameSessionTicket | null = null
  let cachedKey = ''
  let inFlight: Promise<GameSessionTicket | null> | null = null
  let inFlightKey = ''
  let generation = 0

  return {
    invalidate() {
      generation += 1
      cached = null
      cachedKey = ''
      inFlight = null
      inFlightKey = ''
    },
    async get(opts?: GameSessionTicketOptions): Promise<GameSessionTicket | null> {
      if (options.subApp.mode === 'standalone') return null
      const key = `${opts?.mode ?? ''}|${opts?.periodId ?? ''}`
      if (!opts?.forceRefresh && cached && cachedKey === key && options.now() + options.ticketRefreshSkewMs < cached.expiresAt) {
        return cached
      }
      if (!opts?.forceRefresh && inFlight && inFlightKey === key) return inFlight
      const gen = generation
      inFlightKey = key
      let req: Promise<GameSessionTicket | null> | null = null
      req = (async () => {
        try {
          const payload = {
            slug: options.slug,
            ...(opts?.mode ? { mode: opts.mode } : {}),
            ...(opts?.periodId ? { periodId: opts.periodId } : {}),
          }
          const res = await options.subApp.requestCapability<GameSessionTicket>('session.ticket', payload)
          if (!res || typeof res.ticket !== 'string' || !res.ticket) return null
          // 请求期间切了账号：票据属于旧账号，不入缓存。
          if (gen !== generation) return null
          cached = { ...res }
          cachedKey = key
          return cached
        } catch {
          return null
        } finally {
          if (gen === generation && inFlight === req) {
            inFlight = null
            inFlightKey = ''
          }
        }
      })()
      inFlight = req
      return req
    },
  }
}

export interface RuntimeBindingContext {
  subApp: SubAppBridge
  bindings: GameRuntimeBindings
  errorHost?: GameWindowErrorHost
  audioListeners: Set<(muted: boolean) => void>
  safeAreaListeners: Set<(insets: SafeAreaInsets) => void>
  pauseListeners: Set<() => void>
  resumeListeners: Set<() => void>
  reportError: (error: unknown, meta?: Partial<Omit<GameErrorReport, 'message'>>) => Promise<boolean>
}

/** 绑定游戏运行时对象（MasterClock、AudioController、ViewportAdapter 与全局异常捕获），返回清理函数。 */
export function attachRuntimeBindings(ctx: RuntimeBindingContext): () => void {
  const { subApp, bindings, errorHost } = ctx
  let pausedClockByHost = false
  const cleanups: Array<() => void> = []

  if (bindings.audio) {
    bindings.audio.setHostMuted(subApp.muted())
    if (subApp.hidden()) bindings.audio.handleVisibilityChange(true)
    const onAudio = (muted: boolean) => bindings.audio?.setHostMuted(muted)
    ctx.audioListeners.add(onAudio)
    cleanups.push(() => ctx.audioListeners.delete(onAudio))
  }

  const onPause = () => {
    if (bindings.clock && bindings.clock.running() && !bindings.clock.paused()) {
      pausedClockByHost = true
      bindings.clock.pause()
    }
    bindings.audio?.handleVisibilityChange(true)
  }
  const onResume = () => {
    if (bindings.clock && pausedClockByHost) {
      pausedClockByHost = false
      bindings.clock.resume()
    }
    bindings.audio?.handleVisibilityChange(false)
  }
  ctx.pauseListeners.add(onPause)
  ctx.resumeListeners.add(onResume)
  cleanups.push(() => {
    ctx.pauseListeners.delete(onPause)
    ctx.resumeListeners.delete(onResume)
  })

  if (bindings.clock) {
    cleanups.push(
      subApp.onLifecycle((ev) => {
        if (ev.type === 'low_memory') bindings.clock?.setQualityTier('low')
      }),
    )
  }

  if (bindings.viewport) {
    const syncViewport = (insets: SafeAreaInsets) => {
      const layout = bindings.viewport?.layout?.()
      if (layout) bindings.viewport?.resize(layout.screenWidth, layout.screenHeight, insets)
    }
    syncViewport(subApp.safeArea())
    ctx.safeAreaListeners.add(syncViewport)
    cleanups.push(() => ctx.safeAreaListeners.delete(syncViewport))
  }

  if (bindings.captureGlobalErrors !== false && errorHost?.addEventListener) {
    const onError = (ev: unknown) => {
      const rec = (ev ?? {}) as { error?: unknown; message?: string; filename?: string; lineno?: number; colno?: number }
      void ctx.reportError(rec.error ?? rec.message ?? 'Uncaught error', {
        source: 'onerror',
        filename: rec.filename,
        lineno: rec.lineno,
        colno: rec.colno,
      })
    }
    const onRejection = (ev: unknown) => {
      const rec = (ev ?? {}) as { reason?: unknown }
      void ctx.reportError(rec.reason ?? 'Unhandled promise rejection', { source: 'unhandledrejection' })
    }
    errorHost.addEventListener('error', onError)
    errorHost.addEventListener('unhandledrejection', onRejection)
    cleanups.push(() => {
      errorHost.removeEventListener?.('error', onError)
      errorHost.removeEventListener?.('unhandledrejection', onRejection)
    })
  }

  if (bindings.canvas) {
    const onContextLost = () => {
      void ctx.reportError('WebGL context lost', { source: 'webglcontextlost', fatal: true })
    }
    bindings.canvas.addEventListener('webglcontextlost', onContextLost)
    cleanups.push(() => bindings.canvas?.removeEventListener('webglcontextlost', onContextLost))
  }

  return () => {
    for (const fn of cleanups) fn()
    cleanups.length = 0
  }
}
