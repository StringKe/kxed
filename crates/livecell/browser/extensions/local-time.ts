import type { KxedPlugin } from './hooks'

const LOCAL_TIME = 'data-livecell-local-time'
const LOCAL_TZ = 'data-livecell-tz'
const SELECTOR = `time[${LOCAL_TIME}]`
// 只换算带 Z 或时差的时刻：不带时区的时间未知所属时区，new Date 会按本地时区解释，换算结果是错的。
const ZONED = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:\d{2})$/i

// 服务端按 UTC 写出文本，浏览器知道查看者的时区：首屏与每次 morph 之后把标了 data-livecell-local-time 的 <time> 改写成本地时间或元素声明的 data-livecell-tz 业务时区。JS 没有执行或 datetime 不带时区时保留服务端的 UTC 文本。
export const localTimePlugin: KxedPlugin = {
  name: 'kxed:local-time',
  setup(kxed) {
    const dispose = kxed.hook('morph.updated', (detail) => localizeTimes((detail as { element?: Element } | undefined)?.element || document))
    localizeTimes(document)
    return dispose
  },
}

export function localizeTimes(scope: ParentNode, timeZone?: string) {
  const elements = [...scope.querySelectorAll<HTMLTimeElement>(SELECTOR)]
  if (typeof HTMLTimeElement !== 'undefined' && scope instanceof HTMLTimeElement && scope.matches(SELECTOR)) elements.push(scope)
  const locale = typeof document !== 'undefined' ? document.documentElement?.lang || '' : ''
  for (const element of elements) {
    const elementTz = element.getAttribute(LOCAL_TZ)?.trim() || undefined
    const text = localTimeText(element.getAttribute('datetime') || '', element.getAttribute(LOCAL_TIME) || '', locale, elementTz ?? timeZone)
    if (text !== null && element.textContent !== text) element.textContent = text
  }
}

function formatParts(instant: Date, locale: string, timeZone?: string): Intl.DateTimeFormatPart[] {
  // tsconfig 的 lib 停在 ES2017，hourCycle 与 numberingSystem 的类型在 ES2020 才有，浏览器早已支持。
  const base: Intl.DateTimeFormatOptions & { hourCycle: 'h23'; numberingSystem: 'latn' } = {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hourCycle: 'h23',
    numberingSystem: 'latn',
  }
  const normalized = timeZone?.trim() || undefined
  if (normalized) {
    try {
      return new Intl.DateTimeFormat(locale || undefined, { ...base, timeZone: normalized }).formatToParts(instant)
    } catch {
      // 非法 IANA 时区优雅降级为浏览器本地时区，不抛异常中断整页格式化。
    }
  }
  return new Intl.DateTimeFormat(locale || undefined, base).formatToParts(instant)
}

// 与服务端的 `YYYY-MM-DD HH:mm:ss` 同形，原文不带秒时也不写秒，`date` 只写日期。改写后就是目标时区，不再跟时区简称。
export function localTimeText(datetime: string, style: string, locale: string, timeZone?: string): string | null {
  const match = ZONED.exec(datetime.trim())
  if (!match) return null
  const instant = new Date(`${match[1]}T${match[2]}${match[3] ?? ''}${match[4] ?? ''}${match[5].toUpperCase()}`)
  if (Number.isNaN(instant.getTime())) return null
  const parts = formatParts(instant, locale, timeZone)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find((candidate) => candidate.type === type)?.value ?? ''
  const date = `${part('year')}-${part('month')}-${part('day')}`
  if (style === 'date') return date
  const seconds = match[3] ? `:${part('second')}` : ''
  return `${date} ${part('hour')}:${part('minute')}${seconds}`
}
