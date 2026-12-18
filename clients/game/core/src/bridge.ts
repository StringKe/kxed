import { createRoot, createSignal, flush } from 'solid-js'
import {
  createSubAppBridge,
  type SafeAreaInsets,
  type SubAppBridge,
  type SubAppInitialContext,
  type SubAppLifecycleEvent,
} from '@kxed/solid'
import {
  applySafeAreaCssVars,
  attachRuntimeBindings,
  invokeGameShare,
  normalizeErrorReport,
} from './bridge_runtime.js'
import { createScopedGameStorage } from './bridge_storage.js'
import {
  DEFAULT_ALLOWED_GAME_EVENTS,
  type GameBridge,
  type GameBridgeOptions,
  type GameDocumentLike,
  type GameErrorReport,
  type GameLifecyclePhase,
  type GameLocaleChangePayload,
  type GameMilestonePayload,
  type GameMilestoneResult,
  type GamePlayerInfo,
  type GameRuntimeBindings,
  type GameScorePayload,
  type GameScoreResult,
  type GameSessionTicket,
  type GameSharePayload,
  type GameWindowErrorHost,
} from './bridge_types.js'

export { applySafeAreaCssVars } from './bridge_runtime.js'

function addSetListener<T>(set: Set<T>, listener: T): () => void {
  set.add(listener)
  return () => set.delete(listener)
}

/** 创建面向小游戏业务的高层宿主桥接 Facade：统一状态机、运行时联动、安全区、存档、票据与上报。 */
export function createGameBridge(options: GameBridgeOptions): GameBridge {
  const ownsSubApp = !options.bridge
  const {
    slug,
    storagePrefix,
    allowedEvents: allowedList,
    ticketRefreshSkewMs = 30_000,
    errorThrottleMs = 1_000,
    bridge: injectedBridge,
    document: injectedDoc,
    localStorage: injectedStorage,
    errorHost: injectedErrorHost,
    now = () => Date.now(),
    ...transportOptions
  } = options
  const subApp: SubAppBridge = injectedBridge ?? createSubAppBridge({ appId: slug, ...transportOptions })

  const doc = injectedDoc ?? (typeof document !== 'undefined' ? (document as unknown as GameDocumentLike) : undefined)
  const errorHost =
    injectedErrorHost ?? (typeof window !== 'undefined' ? (window as unknown as GameWindowErrorHost) : undefined)
  const allowedEvents = new Set<string>(allowedList ?? DEFAULT_ALLOWED_GAME_EVENTS)

  let disposeRoot = () => {}
  const [phase, setPhase] = createRoot((dispose) => {
    disposeRoot = dispose
    return createSignal<GameLifecyclePhase>('idle')
  })

  let maxProgress = -1
  let loadingCompleted = false
  let quitSent = false
  let disposed = false
  let cachedTicket: GameSessionTicket | null = null
  let ticketInFlight: Promise<GameSessionTicket | null> | null = null
  let accountGeneration = 0
  const lastErrorAt = new Map<string, number>()
  const runtimeCleanups = new Set<() => void>()

  const localeListeners = new Set<(event: GameLocaleChangePayload) => void>()
  const audioListeners = new Set<(muted: boolean) => void>()
  const accountListeners = new Set<(player: GamePlayerInfo) => void>()
  const safeAreaListeners = new Set<(insets: SafeAreaInsets) => void>()
  const pauseListeners = new Set<() => void>()
  const resumeListeners = new Set<() => void>()

  applySafeAreaCssVars(subApp.safeArea(), doc)

  const unsubSubAppLifecycle = subApp.onLifecycle((event: SubAppLifecycleEvent) => {
    if (event.type === 'safe_area') {
      const insets = subApp.safeArea()
      applySafeAreaCssVars(insets, doc)
      for (const fn of safeAreaListeners) fn(insets)
    } else if (event.type === 'locale_change') {
      const payload: GameLocaleChangePayload = {
        locale: event.locale,
        dir: event.dir ?? subApp.dir(),
        regionCode: event.regionCode ?? subApp.regionCode(),
      }
      for (const fn of localeListeners) fn(payload)
    } else if (event.type === 'audio_change') {
      for (const fn of audioListeners) fn(event.muted)
    } else if (event.type === 'account_change') {
      accountGeneration += 1
      cachedTicket = null
      ticketInFlight = null
      const next = subApp.player()
      for (const fn of accountListeners) fn(next)
    } else if (event.type === 'pause') {
      for (const fn of pauseListeners) fn()
    } else if (event.type === 'resume') {
      for (const fn of resumeListeners) fn()
    }
  })

  const safeCapability = async <T = unknown>(capability: string, payload?: unknown): Promise<T | undefined> => {
    if (subApp.mode === 'standalone') return undefined
    try {
      return await subApp.requestCapability<T>(capability, payload)
    } catch {
      return undefined
    }
  }

  const storage = createScopedGameStorage({
    slug,
    prefix: storagePrefix,
    getMode: () => subApp.mode,
    player: subApp.player,
    localStorage: injectedStorage,
    requestCapability: (cap, payload) => subApp.requestCapability(cap, payload),
  })

  const trackEvent = async (name: string, props?: Record<string, unknown>): Promise<boolean> => {
    if (!allowedEvents.has(name)) return false
    if (subApp.mode === 'standalone') return true
    try {
      await subApp.requestCapability('analytics.track', {
        slug: options.slug,
        name,
        props: props ?? {},
        timestamp: now(),
      })
      return true
    } catch {
      return false
    }
  }

  const reportError = async (
    error: unknown,
    meta?: Partial<Omit<GameErrorReport, 'message'>>,
  ): Promise<boolean> => {
    const report = normalizeErrorReport(error, meta)
    const sig = `${report.source}:${report.message}`
    const ts = now()
    const prev = lastErrorAt.get(sig)
    if (prev !== undefined && ts - prev < errorThrottleMs) return false
    lastErrorAt.set(sig, ts)
    if (subApp.mode === 'standalone') return true
    try {
      await subApp.requestCapability('error.report', { slug: options.slug, ...report, timestamp: ts })
      return true
    } catch {
      return false
    }
  }

  const gameplayStop = async (meta?: Record<string, unknown>): Promise<boolean> => {
    if (phase() !== 'playing') return false
    flush(() => setPhase('stopped'))
    await safeCapability('lifecycle.gameplay_stop', { slug: options.slug, ...(meta ?? {}) })
    return true
  }

  return {
    slug: options.slug,
    get mode() {
      return subApp.mode
    },
    subApp,
    ready: subApp.ready,
    phase,
    context: subApp.context,
    safeArea: subApp.safeArea,
    locale: subApp.locale,
    dir: subApp.dir,
    regionCode: subApp.regionCode,
    muted: subApp.muted,
    hidden: subApp.hidden,
    player: subApp.player,
    storage,
    analytics: { allowedEvents, track: trackEvent },

    async whenReady(timeoutMs?: number): Promise<SubAppInitialContext> {
      const ctx = await subApp.whenReady(timeoutMs)
      applySafeAreaCssVars(ctx.safeArea, doc)
      return ctx
    },

    bindRuntime(bindings: GameRuntimeBindings): () => void {
      const inner = attachRuntimeBindings({
        subApp,
        bindings,
        errorHost,
        audioListeners,
        safeAreaListeners,
        pauseListeners,
        resumeListeners,
        reportError,
      })
      const cleanup = () => {
        inner()
        runtimeCleanups.delete(cleanup)
      }
      runtimeCleanups.add(cleanup)
      return cleanup
    },

    async reportLoadingProgress(progress: number): Promise<boolean> {
      if (loadingCompleted || quitSent || !Number.isFinite(progress)) return false
      const clamped = Math.min(1, Math.max(0, progress))
      if (clamped <= maxProgress) return false
      maxProgress = clamped
      if (phase() === 'idle') flush(() => setPhase('loading'))
      await safeCapability('lifecycle.loading_progress', { slug: options.slug, progress: clamped })
      return true
    },

    async loadingFinished(): Promise<boolean> {
      if (loadingCompleted || quitSent) return false
      if (maxProgress < 1) {
        maxProgress = 1
        // 不等待：宿主回复丢失时，「加载完成」通知不能被这次进度上报拖住。
        void safeCapability('lifecycle.loading_progress', { slug: options.slug, progress: 1 })
      }
      loadingCompleted = true
      flush(() => setPhase('ready'))
      await subApp.notifyReady()
      return true
    },

    async gameplayStart(meta?: Record<string, unknown>): Promise<boolean> {
      const current = phase()
      if (current === 'playing' || current === 'quit') return false
      flush(() => setPhase('playing'))
      await safeCapability('lifecycle.gameplay_start', { slug: options.slug, ...(meta ?? {}) })
      return true
    },

    gameplayStop,

    async quit(reason?: string): Promise<boolean> {
      if (quitSent) return false
      if (phase() === 'playing') await gameplayStop({ reason: reason ?? 'quit' })
      quitSent = true
      flush(() => setPhase('quit'))
      await subApp.close(reason)
      return true
    },

    async getSessionTicket(opts?: { forceRefresh?: boolean }): Promise<GameSessionTicket | null> {
      if (subApp.mode === 'standalone') return null
      if (!opts?.forceRefresh && cachedTicket && now() + ticketRefreshSkewMs < cachedTicket.expiresAt) {
        return cachedTicket
      }
      if (!opts?.forceRefresh && ticketInFlight) return ticketInFlight
      const gen = accountGeneration
      ticketInFlight = (async () => {
        try {
          const res = await subApp.requestCapability<GameSessionTicket>('session.ticket', { slug: options.slug })
          if (!res || typeof res.ticket !== 'string' || !res.ticket) return null
          // 请求期间切了账号：票据属于旧账号，不入缓存。
          if (gen !== accountGeneration) return null
          cachedTicket = { ...res }
          return cachedTicket
        } catch {
          return null
        } finally {
          if (gen === accountGeneration) ticketInFlight = null
        }
      })()
      return ticketInFlight
    },

    async submitScore(payload: GameScorePayload): Promise<GameScoreResult> {
      if (!Number.isFinite(payload.score) || payload.score < 0) {
        throw new RangeError(`score must be a finite non-negative number, got ${payload.score}`)
      }
      if (subApp.mode === 'standalone') return { accepted: false, standalone: true }
      const raw = await subApp.requestCapability('score.submit', {
        slug: options.slug,
        trustLevel: 'untrusted_client',
        ...payload,
      })
      return { accepted: true, raw }
    },

    async reportMilestone(payload: GameMilestonePayload): Promise<GameMilestoneResult> {
      if (!payload.milestone || !payload.milestone.trim()) {
        throw new RangeError('milestone must be a non-empty string')
      }
      if (subApp.mode === 'standalone') return { accepted: false, standalone: true }
      const raw = await subApp.requestCapability('milestone.report', {
        slug: options.slug,
        trustLevel: 'untrusted_client',
        ...payload,
      })
      return { accepted: true, raw }
    },

    trackEvent,
    reportError,
    share: (payload?: GameSharePayload) => invokeGameShare(options.slug, subApp, payload, errorHost),
    openLocalePicker: async () => {
      await safeCapability('host.open_locale_picker', { slug: options.slug })
    },
    requestCapability: <T = unknown>(capability: string, payload?: unknown) =>
      subApp.requestCapability<T>(capability, payload),

    onLocaleChange: (listener) => addSetListener(localeListeners, listener),
    onAudioChange: (listener) => addSetListener(audioListeners, listener),
    onAccountChange: (listener) => addSetListener(accountListeners, listener),
    onSafeAreaChange: (listener) => addSetListener(safeAreaListeners, listener),
    onPause: (listener) => addSetListener(pauseListeners, listener),
    onResume: (listener) => addSetListener(resumeListeners, listener),
    onLifecycle: (listener) => subApp.onLifecycle(listener),

    dispose() {
      if (disposed) return
      disposed = true
      cachedTicket = null
      ticketInFlight = null
      for (const fn of Array.from(runtimeCleanups)) fn()
      runtimeCleanups.clear()
      unsubSubAppLifecycle()
      localeListeners.clear()
      audioListeners.clear()
      accountListeners.clear()
      safeAreaListeners.clear()
      pauseListeners.clear()
      resumeListeners.clear()
      if (ownsSubApp) subApp.dispose()
      disposeRoot()
    },
  }
}
