import { createRoot, createSignal, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'

export type MessageDict = Record<string, string>
export type LocaleCatalog = Record<string, MessageDict>
export type I18nParams = Record<string, string | number | bigint | boolean>
export type TextDirection = 'ltr' | 'rtl'

export interface I18nOptions {
  locale: string
  fallbackLocale?: string
  messages: LocaleCatalog
  rtlLocales?: readonly string[]
}

export interface I18nInstance {
  readonly locale: Accessor<string>
  readonly direction: Accessor<TextDirection>
  readonly isRtl: Accessor<boolean>
  setLocale(locale: string): void
  addMessages(locale: string, dict: MessageDict): void
  t(key: string, params?: I18nParams): string
  has(key: string, locale?: string): boolean
  dispose(): void
}

const DEFAULT_RTL_LOCALES: readonly string[] = [
  'ar',
  'dv',
  'fa',
  'he',
  'iw',
  'ps',
  'sd',
  'ug',
  'ur',
  'yi',
]

function primarySubtag(locale: string): string {
  const normalized = locale.trim().toLowerCase().replace(/_/g, '-')
  return normalized.split('-')[0] ?? normalized
}

function interpolate(template: string, params?: I18nParams): string {
  if (!params) return template
  return template.replace(/\{([a-zA-Z0-9_.-]+)\}/g, (raw, name: string) => {
    if (!Object.prototype.hasOwnProperty.call(params, name)) return raw
    return String(params[name])
  })
}

function cloneCatalog(source: LocaleCatalog): LocaleCatalog {
  const copy: LocaleCatalog = {}
  for (const [loc, dict] of Object.entries(source)) {
    copy[loc] = { ...dict }
  }
  return copy
}

/** 创建响应式多语言实例，支持参数插值、动态切换语言与 RTL 方向信号。 */
export function createI18n(options: I18nOptions): I18nInstance {
  const rtlSet = new Set(
    (options.rtlLocales ?? DEFAULT_RTL_LOCALES).map((item) => primarySubtag(item)),
  )
  const fallbackLocale = options.fallbackLocale
  let disposeRoot = () => {}

  return createRoot((dispose) => {
    disposeRoot = dispose
    const [locale, setLocaleSignal] = createSignal(options.locale)
    const [catalog, setCatalog] = createSignal<LocaleCatalog>(cloneCatalog(options.messages))

    const isRtl = () => rtlSet.has(primarySubtag(locale()))
    const direction = (): TextDirection => (isRtl() ? 'rtl' : 'ltr')

    const lookup = (key: string, targetLocale: string): string | undefined => {
      const currentCatalog = catalog()
      const direct = currentCatalog[targetLocale]?.[key]
      if (direct !== undefined) return direct

      const base = primarySubtag(targetLocale)
      if (base !== targetLocale) {
        const baseHit = currentCatalog[base]?.[key]
        if (baseHit !== undefined) return baseHit
      }

      if (fallbackLocale && fallbackLocale !== targetLocale) {
        const fallbackHit = currentCatalog[fallbackLocale]?.[key]
        if (fallbackHit !== undefined) return fallbackHit
        const fallbackBase = primarySubtag(fallbackLocale)
        if (fallbackBase !== fallbackLocale) {
          return currentCatalog[fallbackBase]?.[key]
        }
      }

      return undefined
    }

    return {
      locale,
      direction,
      isRtl,
      setLocale(nextLocale: string) {
        flushWrite(() => setLocaleSignal(nextLocale))
      },
      addMessages(targetLocale: string, dict: MessageDict) {
        flushWrite(() =>
          setCatalog((prev) => ({
            ...prev,
            [targetLocale]: {
              ...(prev[targetLocale] ?? {}),
              ...dict,
            },
          })),
        )
      },
      t(key: string, params?: I18nParams): string {
        const template = lookup(key, locale())
        if (template === undefined) return key
        return interpolate(template, params)
      },
      has(key: string, targetLocale?: string): boolean {
        return lookup(key, targetLocale ?? locale()) !== undefined
      },
      dispose() {
        disposeRoot()
      },
    }
  })
}
