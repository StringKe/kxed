import type { KxedPlugin } from './hooks'

const LOCAL_TIME = 'data-livecell-local-time'
const SELECTOR = `time[${LOCAL_TIME}]`
// 只换算带 Z 或时差的时刻：不带时区的时间不知道原本属于哪个时区，new Date 会按本地时区解释，换算结果是错的。
const ZONED = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:\d{2})$/i

// 服务端按 UTC 写出文本，浏览器知道查看者的时区：首屏与每次 morph 之后把标了 data-livecell-local-time 的
// <time> 改写成本地时间。JS 没有执行或 datetime 不带时区时保留服务端的 UTC 文本。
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
  if (scope instanceof HTMLTimeElement && scope.matches(SELECTOR)) elements.push(scope)
  const locale = document.documentElement.lang
  for (const element of elements) {
    const text = localTimeText(element.getAttribute('datetime') || '', element.getAttribute(LOCAL_TIME) || '', locale, timeZone)
    if (text !== null && element.textContent !== text) element.textContent = text
  }
}

// 与服务端的 `YYYY-MM-DD HH:mm:ss` 同形，后面跟本地时区的简称；原文不带秒时也不写秒。`date` 只写日期。
export function localTimeText(datetime: string, style: string, locale: string, timeZone?: string): string | null {
  const match = ZONED.exec(datetime.trim())
  if (!match) return null
  const instant = new Date(`${match[1]}T${match[2]}${match[3] ?? ''}${match[4] ?? ''}${match[5].toUpperCase()}`)
  if (Number.isNaN(instant.getTime())) return null
  // tsconfig 的 lib 停在 ES2017，hourCycle 与 numberingSystem 的类型在 ES2020 才有，浏览器早已支持。
  const options: Intl.DateTimeFormatOptions & { hourCycle: 'h23'; numberingSystem: 'latn' } = { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23', numberingSystem: 'latn', timeZoneName: 'short', timeZone }
  const parts = new Intl.DateTimeFormat(locale || undefined, options).formatToParts(instant)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find((candidate) => candidate.type === type)?.value ?? ''
  const date = `${part('year')}-${part('month')}-${part('day')}`
  if (style === 'date') return date
  const seconds = match[3] ? `:${part('second')}` : ''
  return `${date} ${part('hour')}:${part('minute')}${seconds} ${part('timeZoneName')}`
}
