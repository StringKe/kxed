import { describe, expect, it } from 'vitest'
import {
  GAME_SYSTEM_FONT_STACKS,
  createGameI18n,
  getBaseLocale,
  getSystemFontProfile,
  normalizeLocaleTag,
  resolveTextDirection,
  type GameI18nDocumentLike,
} from '../src/index.js'

function createMockDoc() {
  const vars = new Map<string, string>()
  const doc: GameI18nDocumentLike = {
    documentElement: {
      lang: '',
      dir: '',
      style: {
        setProperty(name, value) {
          vars.set(name, value)
        },
      },
    },
  }
  return { doc, vars }
}

describe('createGameI18n', () => {
  it('按精确 locale -> base -> en 严格回落并跳过空串，不跨跳其他语种', async () => {
    const { doc, vars } = createMockDoc()
    const i18n = createGameI18n({
      initialLocale: 'hi_in',
      document: doc,
      messages: {
        en: {
          play: 'Play',
          score: 'Score: {value}',
          onlyEn: 'English fallback',
        },
        hi: {
          play: 'खेलें',
          score: '',
        },
        'hi-IN': {
          play: 'अभी खेलें',
        },
        gu: {
          onlyEn: 'ગુજરાતી (不得跨跳)',
        },
      },
    })

    expect(normalizeLocaleTag('hi_in')).toBe('hi-IN')
    expect(getBaseLocale('hi-IN')).toBe('hi')
    expect(i18n.locale()).toBe('hi-IN')
    expect(i18n.dir()).toBe('ltr')
    expect(i18n.t('play')).toBe('अभी खेलें')
    expect(i18n.t('score', { value: 42 })).toBe('Score: 42')
    expect(i18n.t('onlyEn')).toBe('English fallback')
    expect(i18n.hasKey('missing_key')).toBe(false)
    expect(i18n.t('missing_key')).toBe('missing_key')

    expect(doc.documentElement?.lang).toBe('hi-IN')
    expect(doc.documentElement?.dir).toBe('ltr')
    expect(Number(vars.get('--kxed-game-line-height'))).toBeGreaterThanOrEqual(1.6)
    expect(vars.get('--kxed-game-letter-spacing')).toBe('0')

    await i18n.setLocale('ur-IN')
    expect(i18n.dir()).toBe('rtl')
    expect(doc.documentElement?.dir).toBe('rtl')
    expect(doc.documentElement?.lang).toBe('ur-IN')
    const urProfile = getSystemFontProfile('ur-IN')
    expect(urProfile.dir).toBe('rtl')
    expect(urProfile.lineHeight).toBeGreaterThanOrEqual(1.7)
    expect(urProfile.fontFamily).toContain('Geeza Pro')
    expect(urProfile.fontFamily).toContain('Noto Naskh Arabic')
    expect(urProfile.fontFamily.toLowerCase()).not.toContain('nastaliq')

    for (const lang of ['hi-IN', 'mr-IN', 'gu-IN', 'as-IN', 'pa-IN', 'or-IN']) {
      const profile = getSystemFontProfile(lang)
      expect(profile.lineHeight).toBeGreaterThanOrEqual(1.6)
      expect(profile.letterSpacing).toBe('0')
      expect(resolveTextDirection(lang)).toBe('ltr')
    }
    expect(Object.keys(GAME_SYSTEM_FONT_STACKS)).toContain('ur')

    i18n.dispose()
  })

  it('异步 loader 并发切换语言时只保留最后一次切换结果，防竞态回盖', async () => {
    const resolvers = new Map<string, () => void>()
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      messages: { en: { title: 'Arrow Escape' } },
      loader: async (tag) => {
        if (tag === 'en') return { title: 'Arrow Escape' }
        await new Promise<void>((resolve) => {
          resolvers.set(tag, resolve)
        })
        if (tag === 'hi-IN') return { default: { title: 'तीर पलायन' } }
        if (tag === 'gu-IN') return { title: 'તીર બચાવ' }
        return null
      },
    })

    const slowHi = i18n.setLocale('hi-IN')
    const fastGu = i18n.setLocale('gu-IN')

    resolvers.get('gu-IN')?.()
    await Promise.resolve()
    resolvers.get('gu')?.()
    await fastGu

    resolvers.get('hi-IN')?.()
    await Promise.resolve()
    resolvers.get('hi')?.()
    await slowHi

    expect(i18n.locale()).toBe('gu-IN')
    expect(i18n.t('title')).toBe('તીર બચાવ')
    i18n.dispose()
  })
})
