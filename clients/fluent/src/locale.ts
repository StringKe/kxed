export type TextDirection = 'ltr' | 'rtl'

const RTL_LANGUAGES = new Set([
  'ar', 'ckb', 'dv', 'fa', 'he', 'iw', 'ji', 'ku', 'nqo', 'ps', 'sd', 'syr', 'ug', 'ur', 'yi',
])
const RTL_SCRIPTS = new Set(['adlm', 'arab', 'hebr', 'mend', 'nkoo', 'rohg', 'syrc', 'thaa'])

/** 规范 BCP 47 标签的大小写与分隔符；空值或非法标签返回 `undefined`。 */
export function parseLocale(tag: string | null | undefined): string | undefined {
  const cleaned = tag?.trim().replace(/_/g, '-')
  if (!cleaned) return undefined
  try {
    return Intl.getCanonicalLocales(cleaned)[0]
  } catch {
    return undefined
  }
}

export function localeDirection(locale: string): TextDirection {
  const [language = '', ...rest] = locale.toLowerCase().split('-')
  const script = rest.find((part) => /^[a-z]{4}$/.test(part))
  if (script) return RTL_SCRIPTS.has(script) ? 'rtl' : 'ltr'
  return RTL_LANGUAGES.has(language) ? 'rtl' : 'ltr'
}

/** `zh-Hant-TW` 依次给出 `zh-Hant-TW`、`zh-Hant`、`zh`。 */
export function localeAncestry(locale: string): string[] {
  const parts = locale.split('-')
  return parts.map((_, index) => parts.slice(0, parts.length - index).join('-'))
}

/** 查词顺序：请求语言及其上级标签、默认语言、`en`。 */
export function fallbackChain(locale: string, defaultLocale: string): string[] {
  return [...new Set([...localeAncestry(locale), defaultLocale, 'en'])]
}
