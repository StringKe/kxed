import { createSignal, flush, type Accessor } from 'solid-js'
import {
  createFluentI18n,
  parseLocale,
  type FluentI18n,
  type FluentI18nOptions,
  type MessageArgs,
  type MessageUpdateResult,
} from '@kxed/fluent'
import { createSolidFluent } from '@kxed/fluent/solid'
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

export interface GameI18nDocumentLike {
  documentElement?: {
    lang?: string
    dir?: string
    style?: {
      setProperty(name: string, value: string): void
    }
  }
}

/** `resources` 是首帧立即可用的 FTL，`loader` 按语言补齐其余 FTL，`updates` 是云端文案来源。 */
export interface GameI18nOptions
  extends Pick<FluentI18nOptions, 'defaultLocale' | 'resources' | 'loader' | 'updates' | 'onIssue'> {
  initialLocale?: string
  initialDir?: SubAppTextDirection
  /** 仅在提供 loader 时生效；默认为 true，创建后自动异步补齐 initialLocale 的完整文案。 */
  autoLoadInitial?: boolean
  document?: GameI18nDocumentLike
  applyDocumentAttributes?: boolean
}

export interface PreparedGameLocale {
  readonly locale: string
  readonly dir: SubAppTextDirection
  readonly fontProfile: GameFontProfile
  /** 这份结果是否已经作废，此时 `commit()` 返回 `false`。准备图集等资源时用它提前停下。 */
  isStale(): boolean
  commit(): boolean
}

export interface GameI18n {
  readonly locale: Accessor<string>
  readonly dir: Accessor<SubAppTextDirection>
  readonly fontProfile: Accessor<GameFontProfile>
  readonly ready: Accessor<boolean>
  /** 正在使用的云端文案构建号；使用自带文案时为 `undefined`。 */
  readonly messageBuild: Accessor<number | undefined>
  t(key: string, args?: MessageArgs): string
  hasKey(key: string): boolean
  isLocaleLoaded(locale: string): boolean
  prepare(locale: string, dir?: SubAppTextDirection): Promise<PreparedGameLocale>
  setLocale(locale: string, dir?: SubAppTextDirection): Promise<boolean>
  restoreMessages(): Promise<MessageUpdateResult>
  updateMessages(): Promise<MessageUpdateResult>
  dispose(): void
}

function applyDocumentLocale(doc: GameI18nDocumentLike | undefined, locale: string, profile: GameFontProfile): void {
  const el = doc?.documentElement
  if (!el) return
  el.lang = locale
  el.dir = profile.dir
  el.style?.setProperty('--kxed-game-font-family', profile.fontFamily)
  el.style?.setProperty('--kxed-game-line-height', String(profile.lineHeight))
  el.style?.setProperty('--kxed-game-letter-spacing', profile.letterSpacing)
}

/** 游戏多语言管理器：在 Fluent 文案之上补字体栈、宿主指定的方向与页面属性。 */
export function createGameI18n(options: GameI18nOptions = {}): GameI18n {
  const defaultLocale = parseLocale(options.defaultLocale) ?? 'en'
  const initialLocale = parseLocale(options.initialLocale) ?? defaultLocale
  const doc =
    options.applyDocumentAttributes === false
      ? undefined
      : (options.document ?? (typeof document !== 'undefined' ? (document as unknown as GameI18nDocumentLike) : undefined))

  const core: FluentI18n = createFluentI18n({
    locale: initialLocale,
    defaultLocale,
    resources: options.resources,
    loader: options.loader,
    updates: options.updates,
    onIssue: options.onIssue,
  })
  const fluent = createSolidFluent(core)

  let profile = getSystemFontProfile(initialLocale, options.initialDir)
  let loaded = !options.loader
  let disposed = false
  const [initialLoadFailed, setInitialLoadFailed] = createSignal(false)
  applyDocumentLocale(doc, initialLocale, profile)

  // 字体与就绪状态随语言一起换，读取前先读 locale 以跟踪同一次通知。
  const withLocale = <T>(read: () => T): T => {
    fluent.locale()
    return read()
  }

  const prepare = async (tag: string, explicitDir?: SubAppTextDirection): Promise<PreparedGameLocale> => {
    const locale = normalizeLocaleTag(tag)
    const nextProfile = getSystemFontProfile(locale, explicitDir)
    const prepared = await core.prepare(locale)
    return {
      locale,
      dir: nextProfile.dir,
      fontProfile: nextProfile,
      isStale: prepared.isStale,
      commit() {
        if (prepared.isStale()) return false
        // 页面属性先换：写入抛错时文案还没动，恢复属性后整次切换等于没发生。
        try {
          applyDocumentLocale(doc, locale, nextProfile)
        } catch (error) {
          applyDocumentLocale(doc, core.locale(), profile)
          throw error
        }
        profile = nextProfile
        loaded = true
        return prepared.commit()
      },
    }
  }

  const setLocale = async (tag: string, explicitDir?: SubAppTextDirection): Promise<boolean> =>
    (await prepare(tag, explicitDir)).commit()

  if (options.loader && options.autoLoadInitial !== false) {
    // 加载失败也要结束 ready：t() 会回落到内置文案或键名，界面不应一直停在加载中。
    void setLocale(initialLocale, options.initialDir).catch(() => {
      if (!disposed) flush(() => setInitialLoadFailed(true))
    })
  }

  return {
    locale: fluent.locale,
    dir: () => withLocale(() => profile.dir),
    fontProfile: () => withLocale(() => profile),
    ready: () => {
      const failed = initialLoadFailed()
      return withLocale(() => loaded) || failed
    },
    messageBuild: fluent.messageBuild,
    t: fluent.t,
    hasKey: fluent.has,
    isLocaleLoaded: (tag) => !options.loader || core.isLoaded(normalizeLocaleTag(tag)),
    prepare,
    setLocale,
    restoreMessages: core.restoreMessages,
    updateMessages: core.updateMessages,
    dispose() {
      if (disposed) return
      disposed = true
      fluent.dispose()
      core.dispose()
    },
  }
}
