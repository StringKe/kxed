import { describe, expect, it, vi } from 'vitest'
import {
  createGameI18n,
  getSystemFontProfile,
  normalizeLocaleTag,
  resolveTextDirection,
  type GameI18nDocumentLike,
} from '../src/index.js'

function createMockDoc() {
  const vars = new Map<string, string>()
  const doc: GameI18nDocumentLike = {
    documentElement: { lang: '', dir: '', style: { setProperty: (name, value) => void vars.set(name, value) } },
  }
  return { el: doc.documentElement!, doc, vars }
}

function createDeferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => (resolve = done))
  return { promise, resolve }
}

describe('createGameI18n', () => {
  it('换语言时文案、方向、字体和页面属性一起换', async () => {
    const { el, doc, vars } = createMockDoc()
    const i18n = createGameI18n({
      initialLocale: 'hi_in',
      document: doc,
      resources: { en: 'score = Score: { $value }', hi: 'play = खेलें', 'ur-IN': 'play = کھیلیں' },
    })
    expect([i18n.locale(), i18n.t('play'), i18n.t('score', { value: 1200 })]).toEqual(['hi-IN', 'खेलें', 'Score: 1,200'])
    expect([el.lang, el.dir, vars.get('--kxed-game-letter-spacing')]).toEqual(['hi-IN', 'ltr', '0'])
    expect(i18n.hasKey('missing')).toBe(false)

    await i18n.setLocale('ur-IN')
    expect([i18n.t('play'), i18n.dir(), el.lang, el.dir]).toEqual(['کھیلیں', 'rtl', 'ur-IN', 'rtl'])
    expect(i18n.fontProfile().fontFamily).toContain('Noto Naskh Arabic')
    i18n.dispose()
  })

  it('宿主指定的方向优先，只改方向也会生效', async () => {
    const { el, doc } = createMockDoc()
    const i18n = createGameI18n({ initialLocale: 'en', document: doc, resources: { en: 'a = A' } })
    await i18n.setLocale('en', 'rtl')
    expect([i18n.dir(), el.dir]).toEqual(['rtl', 'rtl'])
    i18n.dispose()
  })

  it('启动文案首帧可用，完整文案加载后合并', async () => {
    const full = createDeferred<string>()
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      resources: { en: 'boot = Loading\nkeep = Keep' },
      loader: async (tag) => (tag === 'en' ? { default: await full.promise } : null),
    })
    expect([i18n.t('boot'), i18n.ready(), i18n.isLocaleLoaded('en')]).toEqual(['Loading', false, false])
    full.resolve('boot = Ready\nplay = Play')
    await vi.waitFor(() => expect(i18n.ready()).toBe(true))
    expect([i18n.t('boot'), i18n.t('play'), i18n.t('keep')]).toEqual(['Ready', 'Play', 'Keep'])
    expect(i18n.isLocaleLoaded('en-IN')).toBe(true)
    i18n.dispose()
  })

  it('首次自动加载失败后 ready() 仍变为 true，并回落到启动文案', async () => {
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      loader: async () => {
        throw new Error('network offline')
      },
    })
    expect(i18n.ready()).toBe(false)
    await vi.waitFor(() => expect(i18n.ready()).toBe(true))
    expect(i18n.t('title')).toBe('title')
    i18n.dispose()
  })

  it('加载失败时语言、字体和页面属性都留在原样', async () => {
    const { el, doc } = createMockDoc()
    const i18n = createGameI18n({
      initialLocale: 'en',
      document: doc,
      autoLoadInitial: false,
      resources: { en: 'title = Orbit Tap' },
      loader: async (tag) => {
        if (tag.startsWith('ur')) throw new Error('network offline')
        return null
      },
    })
    await expect(i18n.setLocale('ur-IN')).rejects.toThrow('network offline')
    expect([i18n.locale(), i18n.dir(), el.lang, el.dir]).toEqual(['en', 'ltr', 'en', 'ltr'])
    i18n.dispose()
  })

  it('页面属性写入失败时语言、文案和字体都不变，之后可以重试', async () => {
    let blocked = true
    const applied: string[] = []
    const documentElement = {
      set lang(locale: string) {
        if (blocked && locale === 'ur') throw new Error('blocked')
        applied.push(locale)
      },
    }
    const i18n = createGameI18n({
      initialLocale: 'en',
      document: { documentElement },
      resources: { en: 'play = PLAY', ur: 'play = کھیلیں' },
    })
    await expect(i18n.setLocale('ur')).rejects.toThrow('blocked')
    expect([i18n.locale(), i18n.t('play'), i18n.dir()]).toEqual(['en', 'PLAY', 'ltr'])
    blocked = false
    expect(await i18n.setLocale('ur')).toBe(true)
    expect([i18n.locale(), i18n.dir()]).toEqual(['ur', 'rtl'])
    expect(applied).toEqual(['en', 'en', 'ur'])
    i18n.dispose()
  })

  it('与语言图集并行准备后一起提交，迟到的一次不覆盖新语言', async () => {
    const atlases = { hi: createDeferred<string>(), ur: createDeferred<string>() }
    let activeAtlas = 'atlas-en'
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      resources: { en: 'play = PLAY', hi: 'play = खेलें', ur: 'play = کھیلیں' },
    })
    const switchTo = async (locale: 'hi' | 'ur') => {
      const [prepared, atlas] = await Promise.all([i18n.prepare(locale), atlases[locale].promise])
      const stale = prepared.isStale()
      const applied = prepared.commit()
      expect(applied).toBe(!stale)
      expect(prepared.isStale()).toBe(true)
      if (applied) activeAtlas = atlas
    }
    const slow = switchTo('hi')
    const fast = switchTo('ur')
    atlases.ur.resolve('atlas-ur')
    await fast
    atlases.hi.resolve('atlas-hi')
    await slow
    expect([i18n.locale(), i18n.dir(), i18n.t('play'), activeAtlas]).toEqual(['ur', 'rtl', 'کھیلیں', 'atlas-ur'])
    i18n.dispose()
  })
})

describe('字体与方向', () => {
  it('印度各文字系统的行高足够且不加字距，乌尔都语用 Naskh', () => {
    for (const tag of ['hi-IN', 'mr-IN', 'gu-IN', 'as-IN', 'pa-IN', 'or-IN']) {
      const profile = getSystemFontProfile(tag)
      expect(profile.lineHeight).toBeGreaterThanOrEqual(1.6)
      expect([profile.letterSpacing, profile.dir]).toEqual(['0', 'ltr'])
    }
    expect(getSystemFontProfile('ur-IN').fontFamily.toLowerCase()).not.toContain('nastaliq')
  })

  it('带脚本子标签时按脚本判断方向和字体', () => {
    expect(resolveTextDirection('pa-Arab')).toBe('rtl')
    expect(getSystemFontProfile('pa-Arab').fontFamily).toContain('Geeza Pro')
    expect(getSystemFontProfile('ur-Latn').dir).toBe('ltr')
    expect(normalizeLocaleTag('not a tag')).toBe('en')
  })
})
