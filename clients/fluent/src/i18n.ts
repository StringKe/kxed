import { FluentCatalog, requireLocale, type FluentIssue, type FluentSources, type MessageArgs } from './catalog.js'
import { fallbackChain, localeAncestry, localeDirection, type TextDirection } from './locale.js'
import { MessageUpdateError, type MessageIndex, type MessageUpdateReason, type MessageUpdateSource } from './updates.js'

/** 按需加载一种语言的自带 FTL；没有这种语言时返回空值。可直接返回 `import('./en.ftl?raw')` 的模块。 */
export type FluentLoader = (locale: string) => Promise<string | { default: string } | null | undefined>

export interface FluentI18nOptions {
  locale: string
  defaultLocale?: string
  /** 随程序打包的 FTL，首屏立即可用。 */
  resources?: FluentSources
  loader?: FluentLoader
  /** 云端文案来源，例如 `createDeliveryMessages(...)`。 */
  updates?: MessageUpdateSource
  /** 见 `FluentCatalogOptions.numberingSystem`。 */
  numberingSystem?: 'latn'
  onIssue?: (issue: FluentIssue) => void
}

export type MessageUpdateResult =
  | { readonly status: 'updated' | 'current'; readonly build: number }
  | { readonly status: 'none' }
  | { readonly status: 'failed'; readonly reason: MessageUpdateReason; readonly error: Error }

export interface PreparedLocale {
  readonly locale: string
  readonly dir: TextDirection
  /** 这份结果是否已经作废，此时 `commit()` 返回 `false`。准备图片等资源时用它提前停下。 */
  isStale(): boolean
  /** 换上这种语言。准备期间又切了别的语言、重复提交或实例已释放时返回 `false`。 */
  commit(): boolean
}

export interface FluentI18n {
  locale(): string
  dir(): TextDirection
  /** 正在使用的云端文案构建号；使用自带文案时为 `undefined`。 */
  messageBuild(): number | undefined
  t(key: string, args?: MessageArgs): string
  has(key: string): boolean
  /** `loader` 是否已经给出这种语言或其上级语言的文案。 */
  isLoaded(locale: string): boolean
  /** 语言或文案换上之后调用；返回取消订阅的函数。 */
  subscribe(listener: () => void): () => void
  prepare(locale: string): Promise<PreparedLocale>
  setLocale(locale: string): Promise<boolean>
  /** 换上本机缓存的云端文案，不访问网络。 */
  restoreMessages(): Promise<MessageUpdateResult>
  /** 检查并换上最新的云端文案。失败时正在显示的文案不变。 */
  updateMessages(): Promise<MessageUpdateResult>
  dispose(): void
}

function asUpdateError(error: unknown): MessageUpdateError {
  if (error instanceof MessageUpdateError) return error
  const message = error instanceof Error ? error.message : String(error)
  return new MessageUpdateError('bad_index', message, { cause: error })
}

export function createFluentI18n(options: FluentI18nOptions): FluentI18n {
  const catalog = new FluentCatalog({
    defaultLocale: options.defaultLocale,
    numberingSystem: options.numberingSystem,
    onIssue: options.onIssue,
  })
  for (const [tag, ftl] of Object.entries(options.resources ?? {})) catalog.add(tag, ftl)

  const { loader, updates } = options
  const listeners = new Set<() => void>()
  const requested = new Set<string>()
  const loaded = new Set<string>()
  const loading = new Map<string, Promise<void>>()
  let locale = requireLocale(options.locale)
  let index: MessageIndex | undefined
  let overlay: Record<string, string> = {}
  let switches = 0
  let disposed = false
  let updateQueue: Promise<unknown> = Promise.resolve()

  const notify = () => {
    for (const listener of [...listeners]) listener()
  }

  const loadBuiltIn = (tag: string): Promise<void> => {
    if (!loader || requested.has(tag)) return Promise.resolve()
    let task = loading.get(tag)
    if (!task) {
      task = loader(tag)
        .then((module) => {
          requested.add(tag)
          const ftl = typeof module === 'string' ? module : module?.default
          if (!ftl) return
          catalog.add(tag, ftl)
          loaded.add(tag)
        })
        .finally(() => loading.delete(tag))
      loading.set(tag, task)
    }
    return task
  }

  /** 目标语言的整条回退链都要有，才不会切过去之后先闪一下别的文字。 */
  const loadChain = async (tag: string): Promise<void> => {
    const chain = fallbackChain(tag, catalog.defaultLocale)
    const results = await Promise.allSettled(chain.map(loadBuiltIn))
    const failure = results.find((result) => result.status === 'rejected')
    if (failure && !chain.some((item) => item.split('-')[0] === tag.split('-')[0] && catalog.hasLocale(item))) {
      throw failure.reason
    }
  }

  const loadOverlay = async (
    target: MessageIndex | undefined,
    tag: string,
    present: Readonly<Record<string, string>>,
  ): Promise<Record<string, string>> => {
    if (!updates || !target) return {}
    const wanted = fallbackChain(tag, catalog.defaultLocale).filter((item) => target.locales[item])
    const entries = await Promise.all(
      wanted.map(async (item) => [item, present[item] ?? (await updates.load(target.locales[item]!))] as const),
    )
    return Object.fromEntries(entries)
  }

  const prepare = async (tag: string): Promise<PreparedLocale> => {
    const next = requireLocale(tag)
    const ticket = ++switches
    let used = index
    const [, first] = await Promise.all([
      loadChain(next),
      // 云端文案取不到时照样切换语言，先用自带文案。
      loadOverlay(used, next, overlay).catch(() => ({})),
    ])
    let additions: Record<string, string> = first
    // 等待期间换过新一版文案，按新版重取，避免两版混用。
    while (used !== index) {
      used = index
      additions = await loadOverlay(used, next, overlay).catch(() => ({}))
    }
    let committed = false
    const isStale = () => disposed || committed || ticket !== switches
    return {
      locale: next,
      dir: localeDirection(next),
      isStale,
      commit() {
        if (isStale()) return false
        committed = true
        if (used === index && Object.keys(additions).length > 0) {
          overlay = { ...overlay, ...additions }
          catalog.replaceOverlay(overlay)
        }
        locale = next
        notify()
        return true
      },
    }
  }

  const install = async (next: MessageIndex): Promise<MessageUpdateResult> => {
    const same = index?.build === next.build
    let target = locale
    // 同一版也要核对：切换语言时没下载成的文件在这里补上。
    let sources = await loadOverlay(next, target, same ? overlay : {})
    while (target !== locale) {
      target = locale
      sources = await loadOverlay(next, target, sources)
    }
    if (disposed) return { status: 'none' }
    if (same && Object.keys(sources).every((tag) => tag in overlay)) return { status: 'current', build: next.build }
    if (same) sources = { ...overlay, ...sources }
    catalog.replaceOverlay(sources)
    overlay = sources
    index = next
    notify()
    return { status: 'updated', build: next.build }
  }

  /** 更新逐个执行，慢的旧请求不会盖掉后来的结果。 */
  const enqueue = (task: () => Promise<MessageUpdateResult>): Promise<MessageUpdateResult> => {
    const run = updateQueue.then(async (): Promise<MessageUpdateResult> => {
      if (disposed || !updates) return { status: 'none' }
      try {
        return await task()
      } catch (cause) {
        const error = asUpdateError(cause)
        return { status: 'failed', reason: error.reason, error }
      }
    })
    updateQueue = run
    return run
  }

  return {
    locale: () => locale,
    dir: () => localeDirection(locale),
    messageBuild: () => index?.build,
    t: (key, args) => catalog.format(locale, key, args),
    has: (key) => catalog.has(locale, key),
    isLoaded: (tag) => localeAncestry(requireLocale(tag)).some((item) => loaded.has(item)),
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    prepare,
    async setLocale(tag) {
      return (await prepare(tag)).commit()
    },
    restoreMessages: () =>
      enqueue(async () => {
        const cached = await updates!.restore()
        return cached && cached.build > (index?.build ?? -1) ? install(cached) : { status: 'none' }
      }),
    updateMessages: () =>
      enqueue(async () => {
        const latest = await updates!.latest(index?.build)
        if (!latest) return { status: 'none' }
        const result = await install(latest)
        if (result.status === 'updated') await updates!.commit(latest)
        return result
      }),
    dispose() {
      disposed = true
      listeners.clear()
    },
  }
}
