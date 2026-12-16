import { createRoot, createSignal, flush, type Accessor } from 'solid-js'
import type { SubAppTextDirection } from '@kxed/solid'

export type GameLocaleMessages = Record<string, string>

export interface GameFontProfile {
  readonly fontFamily: string
  readonly lineHeight: number
  readonly letterSpacing: string
  readonly dir: SubAppTextDirection
}

export interface GameI18nDocumentLike {
  documentElement?: {
    lang?: string
    dir?: string
    style?: {
      setProperty(name: string, value: string): void
    }
  }
}

export type GameLocaleLoader = (
  locale: string,
) => Promise<GameLocaleMessages | { default: GameLocaleMessages } | Record<string, unknown> | null | undefined>

export interface GameI18nOptions {
  initialLocale?: string
  defaultLocale?: string
  initialDir?: SubAppTextDirection
  messages?: Record<string, GameLocaleMessages>
  loader?: GameLocaleLoader
  document?: GameI18nDocumentLike
  applyDocumentAttributes?: boolean
}

export interface GameI18n {
  readonly locale: Accessor<string>
  readonly dir: Accessor<SubAppTextDirection>
  readonly fontProfile: Accessor<GameFontProfile>
  readonly ready: Accessor<boolean>
  t(key: string, params?: Record<string, string | number>): string
  hasKey(key: string): boolean
  setLocale(locale: string, dir?: SubAppTextDirection): Promise<void>
  dispose(): void
}

const RTL_BASES = new Set(['ur', 'ar', 'fa', 'he', 'ps', 'sd', 'ug', 'yi'])

/** 全系统字体栈预设：零网页字体，覆盖拉丁、印度各书写系统与乌尔都语 Naskh（禁用 Nastaliq）。 */
export const GAME_SYSTEM_FONT_STACKS: Readonly<Record<string, GameFontProfile>> = Object.freeze({
  default: Object.freeze({
    fontFamily: 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
    lineHeight: 1.45,
    letterSpacing: 'normal',
    dir: 'ltr',
  }),
  hi: Object.freeze({
    fontFamily: '"Kohinoor Devanagari", "Devanagari Sangam MN", "Nirmala UI", "Noto Sans Devanagari", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  mr: Object.freeze({
    fontFamily: '"Kohinoor Devanagari", "Devanagari Sangam MN", "Nirmala UI", "Noto Sans Devanagari", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  gu: Object.freeze({
    fontFamily: '"Kohinoor Gujarati", "Gujarati Sangam MN", "Nirmala UI", "Noto Sans Gujarati", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  as: Object.freeze({
    fontFamily: '"Kohinoor Bangla", "Bangla Sangam MN", "Nirmala UI", "Noto Sans Bengali", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  bn: Object.freeze({
    fontFamily: '"Kohinoor Bangla", "Bangla Sangam MN", "Nirmala UI", "Noto Sans Bengali", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  pa: Object.freeze({
    fontFamily: '"Gurmukhi Sangam MN", "Nirmala UI", "Noto Sans Gurmukhi", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  or: Object.freeze({
    fontFamily: '"Oriya Sangam MN", "Nirmala UI", "Noto Sans Oriya", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  ur: Object.freeze({
    fontFamily: '"Geeza Pro", "Segoe UI", system-ui, -apple-system, "Noto Naskh Arabic", sans-serif',
    lineHeight: 1.75,
    letterSpacing: '0',
    dir: 'rtl',
  }),
  ta: Object.freeze({
    fontFamily: '"Tamil Sangam MN", "Nirmala UI", "Noto Sans Tamil", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  te: Object.freeze({
    fontFamily: '"Telugu Sangam MN", "Nirmala UI", "Noto Sans Telugu", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  kn: Object.freeze({
    fontFamily: '"Kannada Sangam MN", "Nirmala UI", "Noto Sans Kannada", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  ml: Object.freeze({
    fontFamily: '"Malayalam Sangam MN", "Nirmala UI", "Noto Sans Malayalam", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
})

export function normalizeLocaleTag(locale?: string): string {
  if (!locale) return 'en'
  const cleaned = locale.trim().replace(/_/g, '-')
  if (!cleaned) return 'en'
  const parts = cleaned.split('-').filter(Boolean)
  if (parts.length === 0) return 'en'
  const lang = parts[0]!.toLowerCase()
  const rest = parts.slice(1).map((seg) => (seg.length === 2 ? seg.toUpperCase() : seg))
  return [lang, ...rest].join('-')
}

export function getBaseLocale(locale: string): string {
  const normalized = normalizeLocaleTag(locale)
  const idx = normalized.indexOf('-')
  return idx === -1 ? normalized : normalized.slice(0, idx)
}

export function resolveTextDirection(locale: string, explicitDir?: SubAppTextDirection): SubAppTextDirection {
  if (explicitDir === 'ltr' || explicitDir === 'rtl') return explicitDir
  return RTL_BASES.has(getBaseLocale(locale)) ? 'rtl' : 'ltr'
}

export function getSystemFontProfile(locale: string, explicitDir?: SubAppTextDirection): GameFontProfile {
  const base = getBaseLocale(locale)
  const preset = GAME_SYSTEM_FONT_STACKS[base] ?? GAME_SYSTEM_FONT_STACKS.default!
  const dir = explicitDir ?? preset.dir
  return dir === preset.dir ? preset : { ...preset, dir }
}

function unwrapLoadedMessages(raw: unknown): GameLocaleMessages | null {
  if (!raw || typeof raw !== 'object') return null
  if ('default' in raw && raw.default && typeof raw.default === 'object') {
    return raw.default as GameLocaleMessages
  }
  return raw as GameLocaleMessages
}

function interpolate(template: string, params?: Record<string, string | number>): string {
  if (!params) return template
  return template.replace(/\{([a-zA-Z0-9_.-]+)\}/g, (match, name: string) => {
    const value = params[name]
    return value === undefined ? match : String(value)
  })
}

function applyDocumentLocale(
  doc: GameI18nDocumentLike | undefined,
  locale: string,
  profile: GameFontProfile,
): void {
  const el = doc?.documentElement
  if (!el) return
  el.lang = locale
  el.dir = profile.dir
  el.style?.setProperty('--kxed-game-font-family', profile.fontFamily)
  el.style?.setProperty('--kxed-game-line-height', String(profile.lineHeight))
  el.style?.setProperty('--kxed-game-letter-spacing', profile.letterSpacing)
}

/** 轻量游戏多语言管理器：按精确 locale -> base -> defaultLocale 严格回落，自动同步文档方向与系统字体栈。 */
export function createGameI18n(options: GameI18nOptions = {}): GameI18n {
  const defaultLocale = normalizeLocaleTag(options.defaultLocale ?? 'en')
  const initialLocale = normalizeLocaleTag(options.initialLocale ?? defaultLocale)
  const initialDir = resolveTextDirection(initialLocale, options.initialDir)
  const initialProfile = getSystemFontProfile(initialLocale, initialDir)
  const doc = options.document ?? (typeof document !== 'undefined' ? (document as unknown as GameI18nDocumentLike) : undefined)
  const shouldApplyDoc = options.applyDocumentAttributes !== false

  const catalog = new Map<string, GameLocaleMessages>()
  if (options.messages) {
    for (const [tag, dict] of Object.entries(options.messages)) {
      catalog.set(normalizeLocaleTag(tag), { ...dict })
    }
  }

  let disposed = false
  let switchSeq = 0
  let disposeRoot = () => {}

  const signals = createRoot((dispose) => {
    disposeRoot = dispose
    const [locale, setLocaleSignal] = createSignal(initialLocale)
    const [dir, setDirSignal] = createSignal<SubAppTextDirection>(initialDir)
    const [fontProfile, setFontProfileSignal] = createSignal<GameFontProfile>(initialProfile)
    const [ready, setReadySignal] = createSignal(!options.loader)
    const [revision, setRevision] = createSignal(0)
    return {
      locale,
      setLocaleSignal,
      dir,
      setDirSignal,
      fontProfile,
      setFontProfileSignal,
      ready,
      setReadySignal,
      revision,
      setRevision,
    }
  })

  if (shouldApplyDoc) applyDocumentLocale(doc, initialLocale, initialProfile)

  const buildChain = (tag: string): string[] => {
    const normalized = normalizeLocaleTag(tag)
    const base = getBaseLocale(normalized)
    const chain = [normalized]
    if (base !== normalized) chain.push(base)
    if (!chain.includes(defaultLocale)) chain.push(defaultLocale)
    return chain
  }

  const loadTag = async (tag: string): Promise<void> => {
    if (!options.loader || catalog.has(tag)) return
    try {
      const loaded = unwrapLoadedMessages(await options.loader(tag))
      if (loaded) catalog.set(tag, { ...loaded })
    } catch {
      // 缺失某级语言文件时沿回落链继续尝试下一级
    }
  }

  const lookup = (key: string): string | undefined => {
    signals.revision()
    for (const tag of buildChain(signals.locale())) {
      const val = catalog.get(tag)?.[key]
      if (typeof val === 'string' && val.length > 0) return val
    }
    return undefined
  }

  const setLocale = async (nextLocale: string, explicitDir?: SubAppTextDirection): Promise<void> => {
    if (disposed) return
    const seq = ++switchSeq
    const normalized = normalizeLocaleTag(nextLocale)
    const nextDir = resolveTextDirection(normalized, explicitDir)
    const nextProfile = getSystemFontProfile(normalized, nextDir)

    await Promise.all(buildChain(normalized).map((tag) => loadTag(tag)))
    if (disposed || seq !== switchSeq) return

    if (shouldApplyDoc) applyDocumentLocale(doc, normalized, nextProfile)
    flush(() => {
      signals.setLocaleSignal(normalized)
      signals.setDirSignal(nextDir)
      signals.setFontProfileSignal(nextProfile)
      signals.setRevision((n) => n + 1)
      signals.setReadySignal(true)
    })
  }

  if (options.loader) {
    void setLocale(initialLocale, initialDir)
  }

  return {
    locale: signals.locale,
    dir: signals.dir,
    fontProfile: signals.fontProfile,
    ready: signals.ready,
    t(key: string, params?: Record<string, string | number>): string {
      const found = lookup(key)
      return found !== undefined ? interpolate(found, params) : key
    },
    hasKey(key: string): boolean {
      return lookup(key) !== undefined
    },
    setLocale,
    dispose() {
      if (disposed) return
      disposed = true
      catalog.clear()
      disposeRoot()
    },
  }
}
