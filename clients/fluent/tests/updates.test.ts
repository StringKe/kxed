import { getPublicKeyAsync, signAsync, utils } from '@noble/ed25519'
import { createHash } from 'node:crypto'
import { beforeEach, describe, expect, it } from 'vitest'
import { createDeliveryMessages, createFluentI18n, type FluentI18nOptions, type MessageStorage } from '../src/index.js'

const CHANNEL = 'https://app.test/_delivery/updates/shop/stable'
const PACK = `${CHANNEL}/packs/messages`
const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64')
const sha256 = (text: string) => createHash('sha256').update(text).digest('hex')

interface Release {
  build: number
  locales: Record<string, string>
  minClientBuild?: number
  maxClientBuild?: number
}

class Server {
  readonly files = new Map<string, string>()
  readonly requests: string[] = []
  offline = false
  /** 指定路径的响应等到放行才返回。 */
  readonly gates = new Map<string, Promise<void>>()

  private constructor(
    readonly publicKeyBase64: string,
    private readonly secretKey: Uint8Array,
  ) {}

  static async create(): Promise<Server> {
    const secretKey = utils.randomSecretKey()
    return new Server(base64(await getPublicKeyAsync(secretKey)), secretKey)
  }

  async publish({ build, locales, minClientBuild = 0, maxClientBuild }: Release): Promise<void> {
    const entries = Object.entries(locales).map(([tag, ftl]) => {
      const digest = sha256(ftl)
      const file = `${tag}-${digest.slice(0, 16)}.ftl`
      this.files.set(`${PACK}/assets/${file}`, ftl)
      return [tag, { file, sha256: digest, size: Buffer.byteLength(ftl) }]
    })
    const index = JSON.stringify({ format: 1, build, minClientBuild, maxClientBuild, locales: Object.fromEntries(entries) })
    this.files.set(`${PACK}/assets/messages-${build}.json`, index)
    const manifest = JSON.stringify({ id: 'messages', build, url: `assets/messages-${build}.json`, sha256: sha256(index) })
    this.files.set(`${PACK}/pack.json`, manifest)
    this.files.set(`${PACK}/pack.json.sig`, base64(await signAsync(new TextEncoder().encode(manifest), this.secretKey)))
  }

  readonly fetch = async (url: string): Promise<Response> => {
    this.requests.push(url.slice(PACK.length + 1))
    if (this.offline) throw new TypeError('network offline')
    const body = this.files.get(url)
    await this.gates.get(url)
    return body === undefined ? new Response(null, { status: 404 }) : new Response(body)
  }
}

function memoryStorage(): MessageStorage & { entries: Map<string, string> } {
  const entries = new Map<string, string>()
  return {
    entries,
    get: (key) => entries.get(key) ?? null,
    set: (key, value) => void entries.set(key, value),
    remove: (key) => void entries.delete(key),
  }
}

describe('云端文案更新', () => {
  let server: Server
  let storage: ReturnType<typeof memoryStorage>

  beforeEach(async () => {
    server = await Server.create()
    storage = memoryStorage()
  })

  const start = (options: Partial<FluentI18nOptions> & { clientBuild?: number } = {}) => {
    const { clientBuild = 10, ...rest } = options
    return createFluentI18n({
      locale: 'en',
      resources: { en: 'title = Title\nsave = Save', hi: 'title = शीर्षक', ur: 'title = عنوان' },
      updates: createDeliveryMessages({
        channelUrl: CHANNEL,
        publicKeyBase64: server.publicKeyBase64,
        clientBuild,
        storage,
        fetch: server.fetch,
      }),
      ...rest,
    })
  }

  it('只下载当前语言，换上后通知界面，切语言时再取那一种', async () => {
    await server.publish({ build: 1, locales: { en: 'title = New', hi: 'title = नया', ur: 'title = نیا' } })
    const i18n = start()
    let renders = 0
    i18n.subscribe(() => (renders += 1))

    expect(await i18n.updateMessages()).toEqual({ status: 'updated', build: 1 })
    expect([i18n.t('title'), i18n.t('save'), renders]).toEqual(['New', 'Save', 1])
    expect(server.requests.filter((path) => path.endsWith('.ftl'))).toHaveLength(1)

    await i18n.setLocale('hi')
    expect([i18n.t('title'), renders]).toEqual(['नया', 2])
    expect(await i18n.updateMessages()).toEqual({ status: 'current', build: 1 })
    expect(renders).toBe(2)
  })

  it('断网重启后直接用缓存里的文案，换版后清掉旧文件', async () => {
    await server.publish({ build: 1, locales: { en: 'title = First' } })
    await start().updateMessages()
    await server.publish({ build: 2, locales: { en: 'title = Second' } })
    await start().updateMessages()
    expect([...storage.entries.keys()].filter((key) => key.includes(':file:'))).toHaveLength(1)

    server.offline = true
    const i18n = start()
    expect(await i18n.restoreMessages()).toEqual({ status: 'updated', build: 2 })
    expect(i18n.t('title')).toBe('Second')
    expect(await i18n.updateMessages()).toMatchObject({ status: 'failed', reason: 'unavailable' })
    expect(i18n.t('title')).toBe('Second')
  })

  it('签名、摘要不符或重放旧版本时拒绝，正在显示的文案不变', async () => {
    await server.publish({ build: 1, locales: { en: 'title = One' } })
    const replayed = new Map(server.files)
    await server.publish({ build: 2, locales: { en: 'title = Two' } })
    const i18n = start()
    await i18n.updateMessages()

    for (const [url, body] of replayed) server.files.set(url, body)
    expect(await i18n.updateMessages()).toMatchObject({ status: 'failed', reason: 'older_build' })

    await server.publish({ build: 3, locales: { en: 'title = Three' } })
    const ftl = [...server.files.keys()].find((url) => server.files.get(url) === 'title = Three')!
    server.files.set(ftl, 'title = Evil!')
    expect(await i18n.updateMessages()).toMatchObject({ status: 'failed', reason: 'bad_digest' })

    server.files.set(`${PACK}/pack.json`, server.files.get(`${PACK}/pack.json`)!.replace('"build":3', '"build":4'))
    expect(await i18n.updateMessages()).toMatchObject({ status: 'failed', reason: 'bad_signature' })
    expect([i18n.t('title'), i18n.messageBuild()]).toEqual(['Two', 2])
  })

  it('不在适用范围内的客户端不换，升级后也不再使用旧缓存', async () => {
    await server.publish({ build: 1, locales: { en: 'title = For old clients' }, minClientBuild: 5, maxClientBuild: 10 })
    await start({ clientBuild: 10 }).updateMessages()

    const upgraded = start({ clientBuild: 11 })
    expect(await upgraded.restoreMessages()).toEqual({ status: 'none' })
    expect(await upgraded.updateMessages()).toMatchObject({ status: 'failed', reason: 'client_out_of_range' })
    expect(upgraded.t('title')).toBe('Title')
    expect(await start({ clientBuild: 4 }).updateMessages()).toMatchObject({ reason: 'client_out_of_range' })
  })

  it('发布内容去掉某条后回到自带文案，没有发布过时什么都不做', async () => {
    const i18n = start()
    expect(await i18n.updateMessages()).toEqual({ status: 'none' })
    await server.publish({ build: 1, locales: { en: 'title = New' } })
    await i18n.updateMessages()
    await server.publish({ build: 2, locales: {} })
    expect(await i18n.updateMessages()).toEqual({ status: 'updated', build: 2 })
    expect(i18n.t('title')).toBe('Title')
  })

  it('下载途中切换语言，新文案和新语言都生效', async () => {
    await server.publish({ build: 1, locales: { en: 'title = New', hi: 'title = नया' } })
    const slow = [...server.files.keys()].find((url) => server.files.get(url) === 'title = New')!
    let release!: () => void
    server.gates.set(slow, new Promise((resolve) => (release = resolve)))

    const i18n = start()
    const updating = i18n.updateMessages()
    await i18n.setLocale('hi')
    expect(i18n.t('title')).toBe('शीर्षक')
    release()
    await updating
    expect([i18n.locale(), i18n.t('title')]).toEqual(['hi', 'नया'])
  })

  it('切语言时云端文案取不到先用自带文案，下次检查更新时补上', async () => {
    await server.publish({ build: 1, locales: { en: 'title = New', hi: 'title = नया' } })
    const i18n = start()
    await i18n.updateMessages()
    server.offline = true
    expect(await i18n.setLocale('hi')).toBe(true)
    expect(i18n.t('title')).toBe('शीर्षक')
    server.offline = false
    expect(await i18n.updateMessages()).toEqual({ status: 'updated', build: 1 })
    expect(i18n.t('title')).toBe('नया')
  })
})

describe('切换语言', () => {
  it('连续切换只认最后一次，慢的那次不回盖', async () => {
    let release!: (ftl: string) => void
    const i18n = createFluentI18n({
      locale: 'en',
      resources: { en: 'title = Title' },
      loader: (tag) =>
        tag === 'hi' ? new Promise((resolve) => (release = resolve)) : Promise.resolve(tag === 'gu' ? 'title = શીર્ષક' : null),
    })
    const slow = i18n.setLocale('hi')
    expect(await i18n.setLocale('gu')).toBe(true)
    release('title = शीर्षक')
    expect(await slow).toBe(false)
    expect([i18n.locale(), i18n.t('title')]).toEqual(['gu', 'શીર્ષક'])
  })

  it('语言加载失败时留在原语言，恢复后可以重试', async () => {
    let broken = true
    const i18n = createFluentI18n({
      locale: 'en',
      resources: { en: 'title = Title' },
      loader: async (tag) => {
        if (tag !== 'ur') return null
        if (broken) throw new Error('network offline')
        return 'title = عنوان'
      },
    })
    await expect(i18n.setLocale('ur')).rejects.toThrow('network offline')
    expect([i18n.locale(), i18n.t('title')]).toEqual(['en', 'Title'])
    broken = false
    expect(await i18n.setLocale('ur')).toBe(true)
    expect([i18n.dir(), i18n.t('title')]).toEqual(['rtl', 'عنوان'])
  })
})
