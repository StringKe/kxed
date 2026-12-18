import { createRoot, createSignal, flush, type Accessor } from 'solid-js'
import type { SubAppTextDirection } from '@kxed/solid'
import {
  GAME_SYSTEM_FONT_STACKS,
  getBaseLocale,
  getSystemFontProfile,
  normalizeLocaleTag,
  resolveTextDirection,
  type GameFontProfile,
} from './i18n_fonts.js'

export {
  GAME_SYSTEM_FONT_STACKS,
  getBaseLocale,
  getSystemFontProfile,
  normalizeLocaleTag,
  resolveTextDirection,
  type GameFontProfile,
}

export type GameLocaleMessages = Record<string, string>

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
  /** 内置词典：配合 loader 时作为首帧立即可用的启动词条，不阻断后续异步加载完整词典。 */
  messages?: Record<string, GameLocaleMessages>
  loader?: GameLocaleLoader
  /** 仅在提供 loader 时生效；默认为 true，创建后自动异步补齐 initialLocale 完整词典。 */
  autoLoadInitial?: boolean
  document?: GameI18nDocumentLike
  applyDocumentAttributes?: boolean
}

export interface PreparedLocale {
  readonly locale: string
  readonly dir: SubAppTextDirection
  readonly fontProfile: GameFontProfile
  readonly seq: number
  readonly messages: Readonly<Record<string, GameLocaleMessages>>
  isStale(): boolean
  commit(): boolean
}

export interface GameI18n {
  readonly locale: Accessor<string>
  readonly dir: Accessor<SubAppTextDirection>
  readonly fontProfile: Accessor<GameFontProfile>
  readonly ready: Accessor<boolean>
  t(key: string, params?: Record<string, string | number>): string
  hasKey(key: string): boolean
  isLocaleLoaded(locale: string): boolean
  prepare(locale: string, dir?: SubAppTextDirection): Promise<PreparedLocale>
  commit(prepared: PreparedLocale): boolean
  setLocale(locale: string, dir?: SubAppTextDirection): Promise<boolean>
  dispose(): void
}

interface InternalPreparedRecord {
  readonly seq: number
  readonly locale: string
  readonly dir: SubAppTextDirection
  readonly fontProfile: GameFontProfile
  readonly stagedDicts: Map<string, GameLocaleMessages>
  committed: boolean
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
    // 只取自有属性：{constructor}、{toString} 不能取到原型上的函数。
    return Object.hasOwn(params, name) && params[name] !== undefined ? String(params[name]) : match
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

/** 轻量游戏多语言管理器：支持启动词条分段加载、prepare/commit 原子切换与请求序号防乱序回盖。 */
export function createGameI18n(options: GameI18nOptions = {}): GameI18n {
  const defaultLocale = normalizeLocaleTag(options.defaultLocale ?? 'en')
  const initialLocale = normalizeLocaleTag(options.initialLocale ?? defaultLocale)
  const initialDir = resolveTextDirection(initialLocale, options.initialDir)
  const initialProfile = getSystemFontProfile(initialLocale, initialDir)
  const doc = options.document ?? (typeof document !== 'undefined' ? (document as unknown as GameI18nDocumentLike) : undefined)
  const shouldApplyDoc = options.applyDocumentAttributes !== false

  const bootstrapCatalog = new Map<string, GameLocaleMessages>()
  const catalog = new Map<string, GameLocaleMessages>()
  const loadedFullTags = new Set<string>()
  const preparedRecords = new WeakMap<PreparedLocale, InternalPreparedRecord>()

  if (options.messages) {
    for (const [tag, dict] of Object.entries(options.messages)) {
      const normalizedTag = normalizeLocaleTag(tag)
      bootstrapCatalog.set(normalizedTag, { ...dict })
      catalog.set(normalizedTag, { ...dict })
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

  // 从完整标签逐段去掉末尾子标签：zh-Hant-TW -> zh-Hant -> zh。
  const buildTargetTags = (normalized: string): string[] => {
    const tags = [normalized]
    for (let i = normalized.lastIndexOf('-'); i > 0; i = tags[tags.length - 1]!.lastIndexOf('-')) {
      tags.push(tags[tags.length - 1]!.slice(0, i))
    }
    return tags
  }

  const buildChain = (tag: string): string[] => {
    const normalized = normalizeLocaleTag(tag)
    const chain = buildTargetTags(normalized)
    if (!chain.includes(defaultLocale)) chain.push(defaultLocale)
    return chain
  }

  type LoadedTag = { tag: string; dict: GameLocaleMessages | null; error?: unknown }
  // 同一标签的在途请求共用一个 Promise，避免创建时自动加载与紧接的 setLocale 重复请求。
  const inflight = new Map<string, Promise<LoadedTag>>()
  const loadTag = (tag: string): Promise<LoadedTag> => {
    const loader = options.loader
    if (!loader || loadedFullTags.has(tag)) return Promise.resolve({ tag, dict: null })
    const pending = inflight.get(tag)
    if (pending) return pending
    const request = (async (): Promise<LoadedTag> => {
      try {
        const loaded = unwrapLoadedMessages(await loader(tag))
        return { tag, dict: loaded ? { ...loaded } : null }
      } catch (error) {
        return { tag, dict: null, error }
      }
    })().finally(() => inflight.delete(tag))
    inflight.set(tag, request)
    return request
  }

  const lookup = (key: string): string | undefined => {
    signals.revision()
    for (const tag of buildChain(signals.locale())) {
      const val = catalog.get(tag)?.[key]
      if (typeof val === 'string' && val.length > 0) return val
    }
    return undefined
  }

  const commit = (prepared: PreparedLocale): boolean => {
    if (disposed) return false
    const record = preparedRecords.get(prepared)
    if (!record || record.committed || record.seq !== switchSeq) return false

    record.committed = true
    for (const [tag, dict] of record.stagedDicts) {
      catalog.set(tag, { ...dict })
      loadedFullTags.add(tag)
    }

    if (shouldApplyDoc) applyDocumentLocale(doc, record.locale, record.fontProfile)
    flush(() => {
      signals.setLocaleSignal(record.locale)
      signals.setDirSignal(record.dir)
      signals.setFontProfileSignal(record.fontProfile)
      signals.setRevision((n) => n + 1)
      signals.setReadySignal(true)
    })
    return true
  }

  const prepare = async (nextLocale: string, explicitDir?: SubAppTextDirection): Promise<PreparedLocale> => {
    const normalized = normalizeLocaleTag(nextLocale)
    const nextDir = resolveTextDirection(normalized, explicitDir)
    const nextProfile = getSystemFontProfile(normalized, nextDir)

    if (disposed) {
      return {
        locale: normalized,
        dir: nextDir,
        fontProfile: nextProfile,
        seq: switchSeq,
        messages: Object.freeze({}),
        isStale: () => true,
        commit: () => false,
      }
    }

    const seq = ++switchSeq
    const chain = buildChain(normalized)
    const targetTags = buildTargetTags(normalized)
    const results = await Promise.all(chain.map((tag) => loadTag(tag)))

    const stagedDicts = new Map<string, GameLocaleMessages>()
    const errors = new Map<string, unknown>()
    for (const item of results) {
      if (item.dict) {
        stagedDicts.set(item.tag, {
          ...(bootstrapCatalog.get(item.tag) ?? {}),
          ...item.dict,
        })
      } else if (item.error !== undefined) {
        errors.set(item.tag, item.error)
      }
    }

    if (options.loader) {
      const anyTargetLoaded = targetTags.some((tag) => loadedFullTags.has(tag) || stagedDicts.has(tag))
      const firstTargetError = targetTags.find((tag) => errors.has(tag))
      if (!anyTargetLoaded && firstTargetError !== undefined) {
        throw errors.get(firstTargetError)
      }
    }

    const snapshot: Record<string, GameLocaleMessages> = {}
    for (const [tag, dict] of stagedDicts) {
      snapshot[tag] = { ...dict }
    }

    const record: InternalPreparedRecord = {
      seq,
      locale: normalized,
      dir: nextDir,
      fontProfile: nextProfile,
      stagedDicts,
      committed: false,
    }

    const handle: PreparedLocale = {
      locale: normalized,
      dir: nextDir,
      fontProfile: nextProfile,
      seq,
      messages: Object.freeze(snapshot),
      isStale: () => disposed || record.committed || record.seq !== switchSeq,
      commit: () => commit(handle),
    }

    preparedRecords.set(handle, record)
    return handle
  }

  const setLocale = async (nextLocale: string, explicitDir?: SubAppTextDirection): Promise<boolean> => {
    if (disposed) return false
    const prepared = await prepare(nextLocale, explicitDir)
    return commit(prepared)
  }

  if (options.loader && options.autoLoadInitial !== false) {
    // 加载失败也要结束 ready：t() 会回落到内置词条或 key，界面不应一直停在加载中。
    void setLocale(initialLocale, initialDir).catch(() => {
      if (!disposed) flush(() => signals.setReadySignal(true))
    })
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
    isLocaleLoaded(tag: string): boolean {
      if (!options.loader) return true
      return buildTargetTags(normalizeLocaleTag(tag)).some((item) => loadedFullTags.has(item))
    },
    prepare,
    commit,
    setLocale,
    dispose() {
      if (disposed) return
      disposed = true
      switchSeq += 1
      catalog.clear()
      bootstrapCatalog.clear()
      loadedFullTags.clear()
      disposeRoot()
    },
  }
}
