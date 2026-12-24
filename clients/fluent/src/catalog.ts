import { FluentBundle, FluentResource, type FluentVariable } from '@fluent/bundle'
import { NUMBER, createDatetime, fluentNumber, type NumberingSystem } from './functions.js'
import { fallbackChain, localeDirection, parseLocale } from './locale.js'

export type MessageArgs = Readonly<Record<string, string | number>>

/** 语言标签到 FTL 源码。 */
export type FluentSources = Readonly<Record<string, string>>

export interface FluentIssue {
  readonly kind: 'missing' | 'format'
  readonly locale: string
  readonly key: string
  readonly errors: readonly Error[]
}

export interface FluentCatalogOptions {
  defaultLocale?: string
  /** 固定用 `0-9`。缺省按语言自己的习惯，同一种语言在不同浏览器里可能不同（mr 在 Chrome 是 `१२`，在 Safari 是 `12`）。 */
  numberingSystem?: NumberingSystem
  /** 缺键或插值出错时调用，同一语言的同一个键只报一次。 */
  onIssue?: (issue: FluentIssue) => void
}

export function requireLocale(tag: string): string {
  const locale = parseLocale(tag)
  if (!locale) throw new RangeError(`\`${tag}\` is not a valid BCP 47 language tag`)
  return locale
}

function createBundle(locale: string, numberingSystem?: NumberingSystem): FluentBundle {
  // Intl 不认识的语言按 en 输出，不落到运行环境的系统语言。
  return new FluentBundle([locale, 'en'], {
    functions: { NUMBER, DATETIME: createDatetime(numberingSystem) },
    // 与服务端一致：只有从右到左的语言插入双向隔离符。
    useIsolating: localeDirection(locale) === 'rtl',
  })
}

function toVariables(args: MessageArgs, numberingSystem?: NumberingSystem): Record<string, FluentVariable> {
  return Object.fromEntries(
    Object.entries(args).map(([name, value]) => [name, typeof value === 'number' ? fluentNumber(value, numberingSystem) : value]),
  )
}

/** 只含一个数字的隔离段。 */
const ISOLATED_NUMBER = /\u2068(\p{N}+(?:[.,:\u066b\u066c]\p{N}+)*)\u2069/gu

/** 自带文案加一层可整体替换的更新文案。同一语言的两层合并编译，更新里的条目可以引用自带的术语和消息。 */
export class FluentCatalog {
  readonly defaultLocale: string
  private readonly base = new Map<string, FluentResource[]>()
  private overlay: ReadonlyMap<string, readonly FluentResource[]> = new Map()
  private bundles = new Map<string, FluentBundle>()
  private readonly reported = new Set<string>()
  private readonly numberingSystem?: NumberingSystem
  private readonly onIssue?: (issue: FluentIssue) => void

  constructor(options: FluentCatalogOptions = {}) {
    this.defaultLocale = requireLocale(options.defaultLocale ?? 'en')
    this.numberingSystem = options.numberingSystem
    this.onIssue = options.onIssue
  }

  /** 加入自带文案，同名键以后加入的为准。 */
  add(tag: string, ftl: string): void {
    const locale = requireLocale(tag)
    this.base.set(locale, [...(this.base.get(locale) ?? []), new FluentResource(ftl)])
    this.bundles.delete(locale)
  }

  /** 整体替换更新层。先全部解析再换上，中途抛错时旧文案不变。 */
  replaceOverlay(sources: FluentSources): void {
    const next = new Map<string, FluentResource[]>()
    for (const [tag, ftl] of Object.entries(sources)) {
      const locale = requireLocale(tag)
      next.set(locale, [...(next.get(locale) ?? []), new FluentResource(ftl)])
    }
    this.overlay = next
    this.bundles.clear()
    this.reported.clear()
  }

  clearOverlay(): void {
    this.replaceOverlay({})
  }

  hasLocale(tag: string): boolean {
    const locale = parseLocale(tag)
    return locale !== undefined && (this.base.has(locale) || this.overlay.has(locale))
  }

  has(tag: string, key: string): boolean {
    return this.find(requireLocale(tag), key) !== undefined
  }

  /** 查不到返回 `undefined`，不上报缺键。 */
  get(tag: string, key: string, args?: MessageArgs): string | undefined {
    const found = this.find(requireLocale(tag), key)
    if (!found) return undefined
    const errors: Error[] = []
    const text = found.bundle.formatPattern(found.pattern, args ? toVariables(args, this.numberingSystem) : null, errors)
    if (errors.length > 0) this.report({ kind: 'format', locale: found.locale, key, errors })
    // 纯数字去掉隔离，`3/5` 这类两数并排才不会显示成 `5/3`。
    return text.replace(ISOLATED_NUMBER, '$1')
  }

  /** 查不到返回键名并上报一次。 */
  format(tag: string, key: string, args?: MessageArgs): string {
    const text = this.get(tag, key, args)
    if (text !== undefined) return text
    this.report({ kind: 'missing', locale: requireLocale(tag), key, errors: [] })
    return key
  }

  private find(locale: string, key: string) {
    for (const candidate of fallbackChain(locale, this.defaultLocale)) {
      const bundle = this.bundle(candidate)
      const pattern = bundle?.getMessage(key)?.value
      if (bundle && pattern) return { locale: candidate, bundle, pattern }
    }
    return undefined
  }

  private bundle(locale: string): FluentBundle | undefined {
    const compiled = this.bundles.get(locale)
    if (compiled) return compiled
    const resources = [...(this.base.get(locale) ?? []), ...(this.overlay.get(locale) ?? [])]
    if (resources.length === 0) return undefined
    const bundle = createBundle(locale, this.numberingSystem)
    for (const resource of resources) bundle.addResource(resource, { allowOverrides: true })
    this.bundles.set(locale, bundle)
    return bundle
  }

  private report(issue: FluentIssue): void {
    const id = `${issue.kind}\0${issue.locale}\0${issue.key}`
    if (!this.onIssue || this.reported.has(id)) return
    this.reported.add(id)
    this.onIssue(issue)
  }
}
