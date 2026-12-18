import type { SubAppTextDirection } from '@kxed/solid'

export interface GameFontProfile {
  readonly fontFamily: string
  readonly lineHeight: number
  readonly letterSpacing: string
  readonly dir: SubAppTextDirection
}

const RTL_BASES = new Set(['ur', 'ar', 'fa', 'he', 'ps', 'sd', 'ug', 'yi'])
const RTL_SCRIPTS = new Set(['arab', 'hebr', 'thaa', 'syrc', 'adlm', 'nkoo', 'rohg'])

const DEVANAGARI_PROFILE: GameFontProfile = Object.freeze({
  fontFamily: '"Kohinoor Devanagari", "Devanagari Sangam MN", "Nirmala UI", "Noto Sans Devanagari", system-ui, sans-serif',
  lineHeight: 1.65,
  letterSpacing: '0',
  dir: 'ltr',
})

const BENGALI_PROFILE: GameFontProfile = Object.freeze({
  fontFamily: '"Kohinoor Bangla", "Bangla Sangam MN", "Nirmala UI", "Noto Sans Bengali", system-ui, sans-serif',
  lineHeight: 1.65,
  letterSpacing: '0',
  dir: 'ltr',
})

/** 全系统字体栈预设：零网页字体，覆盖拉丁、印度各书写系统与乌尔都语 Naskh（禁用 Nastaliq）。 */
export const GAME_SYSTEM_FONT_STACKS: Readonly<Record<string, GameFontProfile>> = Object.freeze({
  default: Object.freeze({
    fontFamily: 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
    lineHeight: 1.45,
    letterSpacing: 'normal',
    dir: 'ltr',
  }),
  hi: DEVANAGARI_PROFILE,
  mr: DEVANAGARI_PROFILE,
  gu: Object.freeze({
    fontFamily: '"Kohinoor Gujarati", "Gujarati Sangam MN", "Nirmala UI", "Noto Sans Gujarati", system-ui, sans-serif',
    lineHeight: 1.65,
    letterSpacing: '0',
    dir: 'ltr',
  }),
  as: BENGALI_PROFILE,
  bn: BENGALI_PROFILE,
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

/** 标签带四位脚本子标签时返回小写脚本，如 `pa-Arab` 返回 `arab`。 */
function getScriptSubtag(locale: string): string | undefined {
  return normalizeLocaleTag(locale).split('-').slice(1).find((seg) => seg.length === 4 && /^[a-z]+$/i.test(seg))?.toLowerCase()
}

export function resolveTextDirection(locale: string, explicitDir?: SubAppTextDirection): SubAppTextDirection {
  if (explicitDir === 'ltr' || explicitDir === 'rtl') return explicitDir
  const script = getScriptSubtag(locale)
  if (script) return RTL_SCRIPTS.has(script) ? 'rtl' : 'ltr'
  return RTL_BASES.has(getBaseLocale(locale)) ? 'rtl' : 'ltr'
}

export function getSystemFontProfile(locale: string, explicitDir?: SubAppTextDirection): GameFontProfile {
  const script = getScriptSubtag(locale)
  // 预设按语言基码建，脚本与基码不一致时借用同脚本的预设：阿拉伯文用 ur，拉丁文用默认。
  const base = script === 'arab' ? 'ur' : script === 'latn' ? 'default' : getBaseLocale(locale)
  const preset = GAME_SYSTEM_FONT_STACKS[base] ?? GAME_SYSTEM_FONT_STACKS.default!
  const dir = explicitDir ?? preset.dir
  return dir === preset.dir ? preset : { ...preset, dir }
}
