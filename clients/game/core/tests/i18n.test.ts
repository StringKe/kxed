import { describe, expect, it, vi } from 'vitest'
import {
  GAME_SYSTEM_FONT_STACKS,
  createGameI18n,
  getBaseLocale,
  getSystemFontProfile,
  normalizeLocaleTag,
  resolveTextDirection,
  type GameI18nDocumentLike,
  type GameLocaleMessages,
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

interface Deferred<T> {
  readonly promise: Promise<T>
  resolve(value: T): void
  reject(reason: unknown): void
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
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

  it('有同语种启动词条时首帧立即可用，且仍会通过 loader 加载并合并完整词典', async () => {
    const loaderCalls: string[] = []
    const hiDeferred = createDeferred<GameLocaleMessages>()
    const enDeferred = createDeferred<GameLocaleMessages>()

    const i18n = createGameI18n({
      initialLocale: 'hi-IN',
      defaultLocale: 'en',
      applyDocumentAttributes: false,
      autoLoadInitial: false,
      messages: {
        en: { boot: 'Loading...', sharedOnlyInBoot: 'Boot EN' },
        'hi-IN': { boot: 'लोड हो रहा है...', keepFromBoot: 'प्रारंभ' },
      },
      loader: async (tag) => {
        loaderCalls.push(tag)
        if (tag === 'hi-IN') return await hiDeferred.promise
        if (tag === 'en') return await enDeferred.promise
        return null
      },
    })

    // 启动词条首帧同步可用，完整词典尚未加载
    expect(i18n.locale()).toBe('hi-IN')
    expect(i18n.ready()).toBe(false)
    expect(i18n.isLocaleLoaded('hi-IN')).toBe(false)
    expect(i18n.t('boot')).toBe('लोड हो रहा है...')
    expect(i18n.hasKey('play')).toBe(false)

    const preparedPromise = i18n.prepare('hi-IN')
    hiDeferred.resolve({ boot: 'खेल तैयार है', play: 'अभी खेलें' })
    enDeferred.resolve({ boot: 'Ready', play: 'Play Now', onlyEnFull: 'Full EN' })
    const prepared = await preparedPromise

    // prepare 成功但未 commit 前，当前生效词典与状态不变
    expect(loaderCalls).toContain('hi-IN')
    expect(loaderCalls).toContain('en')
    expect(i18n.t('boot')).toBe('लोड हो रहा है...')
    expect(i18n.hasKey('play')).toBe(false)
    expect(i18n.ready()).toBe(false)
    expect(prepared.isStale()).toBe(false)

    // commit 后原子生效，合并保留启动词条中独有键
    expect(prepared.commit()).toBe(true)
    expect(prepared.commit()).toBe(false)
    expect(i18n.ready()).toBe(true)
    expect(i18n.isLocaleLoaded('hi-IN')).toBe(true)
    expect(i18n.t('boot')).toBe('खेल तैयार है')
    expect(i18n.t('play')).toBe('अभी खेलें')
    expect(i18n.t('keepFromBoot')).toBe('प्रारंभ')
    expect(i18n.t('onlyEnFull')).toBe('Full EN')

    // 已完整加载的语种再次切换命中缓存，不再重复拉取 hi-IN
    const callsBeforeRepeat = loaderCalls.filter((t) => t === 'hi-IN').length
    const second = await i18n.prepare('hi-IN')
    expect(i18n.commit(second)).toBe(true)
    expect(loaderCalls.filter((t) => t === 'hi-IN').length).toBe(callsBeforeRepeat)

    i18n.dispose()
  })

  it('prepare 与 setLocale 加载失败时保留旧词典和文档属性，后续重试可恢复', async () => {
    const { doc } = createMockDoc()
    let failUr = true

    const i18n = createGameI18n({
      initialLocale: 'en',
      document: doc,
      autoLoadInitial: false,
      messages: {
        en: { title: 'Orbit Tap', subtitle: 'Boot EN' },
        'ur-IN': { title: 'شروع' },
      },
      loader: async (tag) => {
        if (tag === 'en') return { title: 'Orbit Tap Full', subtitle: 'Ready' }
        if (tag === 'ur-IN' || tag === 'ur') {
          if (failUr) throw new Error('network offline')
          return tag === 'ur-IN' ? { title: 'آربٹ ٹیپ', subtitle: 'تیار' } : null
        }
        return null
      },
    })

    await expect(i18n.setLocale('en')).resolves.toBe(true)
    expect(i18n.locale()).toBe('en')
    expect(i18n.t('title')).toBe('Orbit Tap Full')
    expect(doc.documentElement?.lang).toBe('en')
    expect(doc.documentElement?.dir).toBe('ltr')

    await expect(i18n.prepare('ur-IN')).rejects.toThrow('network offline')
    expect(i18n.locale()).toBe('en')
    expect(i18n.dir()).toBe('ltr')
    expect(i18n.t('title')).toBe('Orbit Tap Full')
    expect(doc.documentElement?.lang).toBe('en')
    expect(doc.documentElement?.dir).toBe('ltr')

    await expect(i18n.setLocale('ur-IN')).rejects.toThrow('network offline')
    expect(i18n.locale()).toBe('en')
    expect(i18n.t('title')).toBe('Orbit Tap Full')

    failUr = false
    const preparedUr = await i18n.prepare('ur-IN')
    expect(i18n.locale()).toBe('en')
    expect(preparedUr.commit()).toBe(true)
    expect(i18n.locale()).toBe('ur-IN')
    expect(i18n.dir()).toBe('rtl')
    expect(i18n.t('title')).toBe('آربٹ ٹیپ')
    expect(doc.documentElement?.lang).toBe('ur-IN')
    expect(doc.documentElement?.dir).toBe('rtl')

    i18n.dispose()
  })

  it('快速连切 A、B、A 时按请求序号丢弃过期结果，最终稳定停在最后一次选择', async () => {
    const queueA: Array<Deferred<GameLocaleMessages>> = []
    const queueB: Array<Deferred<GameLocaleMessages>> = []

    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      autoLoadInitial: false,
      messages: { en: { title: 'English' } },
      loader: async (tag) => {
        if (tag === 'en') return { title: 'English Full' }
        if (tag === 'hi') {
          const d = createDeferred<GameLocaleMessages>()
          queueA.push(d)
          return await d.promise
        }
        if (tag === 'gu') {
          const d = createDeferred<GameLocaleMessages>()
          queueB.push(d)
          return await d.promise
        }
        return null
      },
    })

    // 快速连切：A(seq=1) -> B(seq=2) -> A(seq=3)，A 的在途请求共用一次加载
    const firstA = i18n.setLocale('hi')
    const middleB = i18n.setLocale('gu')
    const lastA = i18n.setLocale('hi')

    expect(queueA).toHaveLength(1)
    expect(queueB).toHaveLength(1)

    // B 最先返回，但因已有更新的 seq=3，不得生效
    queueB[0]!.resolve({ title: 'Gujarati B' })
    await expect(middleB).resolves.toBe(false)
    expect(i18n.locale()).toBe('en')
    expect(i18n.t('title')).toBe('English')

    // A 返回：最后一次选择提交生效，较早的 seq=1 必须丢弃，不能回盖
    queueA[0]!.resolve({ title: 'Hindi A Final' })
    await expect(lastA).resolves.toBe(true)
    await expect(firstA).resolves.toBe(false)
    expect(i18n.locale()).toBe('hi')
    expect(i18n.t('title')).toBe('Hindi A Final')

    i18n.dispose()
  })

  it('最小用例：prepare 与语言图集并行加载后原子提交，迟到的 prepare 不覆盖新语言', async () => {
    const hiAtlas = createDeferred<{ frame: string }>()
    const urAtlas = createDeferred<{ frame: string }>()
    let activeAtlas = 'atlas-en'

    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      autoLoadInitial: false,
      messages: { en: { play: 'PLAY' } },
      loader: async (tag) => {
        if (tag === 'hi') return { play: 'खेलें' }
        if (tag === 'ur') return { play: 'کھیلیں' }
        if (tag === 'en') return { play: 'PLAY' }
        return null
      },
    })

    const switchWithAtlas = async (locale: string, atlasPromise: Promise<{ frame: string }>) => {
      const [prepared, atlas] = await Promise.all([i18n.prepare(locale), atlasPromise])
      if (prepared.commit()) {
        activeAtlas = atlas.frame
      }
    }

    const slowSwitch = switchWithAtlas('hi', hiAtlas.promise)
    const fastSwitch = switchWithAtlas('ur', urAtlas.promise)

    urAtlas.resolve({ frame: 'atlas-ur' })
    await fastSwitch
    expect(i18n.locale()).toBe('ur')
    expect(i18n.t('play')).toBe('کھیلیں')
    expect(activeAtlas).toBe('atlas-ur')

    hiAtlas.resolve({ frame: 'atlas-hi' })
    await slowSwitch
    expect(i18n.locale()).toBe('ur')
    expect(i18n.t('play')).toBe('کھیلیں')
    expect(activeAtlas).toBe('atlas-ur')

    i18n.dispose()
  })

  it('首次自动加载失败后 ready() 仍变为 true，并回落到内置词条', async () => {
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      messages: { en: { title: 'Boot' } },
      loader: async () => {
        throw new Error('network offline')
      },
    })
    expect(i18n.ready()).toBe(false)
    await vi.waitFor(() => expect(i18n.ready()).toBe(true))
    expect(i18n.t('title')).toBe('Boot')
    expect(i18n.t('missing')).toBe('missing')
    i18n.dispose()
  })

  it('带脚本子标签的语言先回落到 language-script 词典', async () => {
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      autoLoadInitial: false,
      messages: { en: { title: 'Title' }, zh: { title: '简体' }, 'zh-Hant': { title: '繁體' } },
    })
    await i18n.setLocale('zh-Hant-TW')
    expect(i18n.t('title')).toBe('繁體')
    i18n.dispose()
  })

  it('同一语言包的在途请求只发一次', async () => {
    const calls: string[] = []
    const gate = createDeferred<GameLocaleMessages>()
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      loader: async (tag) => {
        calls.push(tag)
        return tag === 'en' ? await gate.promise : null
      },
    })
    const switched = i18n.setLocale('en')
    gate.resolve({ title: 'Title' })
    await switched
    await vi.waitFor(() => expect(i18n.ready()).toBe(true))
    expect(calls.filter((t) => t === 'en')).toHaveLength(1)
    i18n.dispose()
  })

  it('带脚本子标签时按脚本判断方向和字体', () => {
    expect(resolveTextDirection('pa-Arab')).toBe('rtl')
    expect(getSystemFontProfile('pa-Arab').fontFamily).toContain('Geeza Pro')
    expect(resolveTextDirection('ur-Latn')).toBe('ltr')
    expect(getSystemFontProfile('ur-Latn').dir).toBe('ltr')
    expect(resolveTextDirection('pa-IN')).toBe('ltr')
  })
})
