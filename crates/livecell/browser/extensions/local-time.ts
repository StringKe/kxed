import { markToday } from './date-range-calendar'
import type { KxedPlugin } from './hooks'

const LOCAL_TIME = 'data-livecell-local-time'
const LOCAL_TZ = 'data-livecell-tz'
const SELECTOR = `time[${LOCAL_TIME}]`
const TZ_CLOCK = 'data-kxed-tz-clock'
const TZ_CLOCK_SELECTOR = `time[${TZ_CLOCK}]`
const TZ_ATTR = 'data-kxed-timezone'
const TZ_LOCAL_ROW = '[data-kxed-tz-local]'
const TZ_LOCAL_NAME = '[data-kxed-tz-local-name]'
const TZ_LOCAL_CLOCK = '[data-kxed-tz-local-clock]'
const TZ_DUAL_ATTR = 'data-kxed-tz-dual'
// 只换算带 Z 或时差的时刻：不带时区的时间未知所属时区，new Date 会按本地时区解释，换算结果是错的。
const ZONED = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:\d{2})$/i

const LEGACY_IANA_ALIASES: Record<string, string> = {
  'asia/calcutta': 'Asia/Kolkata',
  'asia/saigon': 'Asia/Ho_Chi_Minh',
  'asia/katmandu': 'Asia/Kathmandu',
  'asia/rangoon': 'Asia/Yangon',
  'asia/chungking': 'Asia/Shanghai',
  'asia/chongqing': 'Asia/Shanghai',
  'asia/harbin': 'Asia/Shanghai',
  prc: 'Asia/Shanghai',
  roc: 'Asia/Taipei',
  rok: 'Asia/Seoul',
  japan: 'Asia/Tokyo',
  singapore: 'Asia/Singapore',
  hongkong: 'Asia/Hong_Kong',
  'us/eastern': 'America/New_York',
  'us/central': 'America/Chicago',
  'us/mountain': 'America/Denver',
  'us/pacific': 'America/Los_Angeles',
  'us/alaska': 'America/Anchorage',
  'us/hawaii': 'Pacific/Honolulu',
  'us/arizona': 'America/Phoenix',
  'europe/kiev': 'Europe/Kyiv',
  'europe/belfast': 'Europe/London',
  'america/buenos_aires': 'America/Argentina/Buenos_Aires',
  'etc/utc': 'UTC',
  'etc/gmt': 'UTC',
  gmt: 'UTC',
  utc: 'UTC',
}

// 服务端按 UTC 写出文本，浏览器知道查看者的时区：首屏与每次 morph 之后把标了 data-livecell-local-time 的 <time> 改写成本地时间、相对时间或元素声明的 data-livecell-tz 业务时区，并驱动顶栏时区切换器的每秒实时时钟与跨时区双行对照。
export const localTimePlugin: KxedPlugin = {
  name: 'kxed:local-time',
  setup(kxed) {
    const dispose = kxed.hook('morph.updated', (detail) => {
      const scope = (detail as { element?: Element } | undefined)?.element || document
      localizeTimes(scope)
      markToday(document)
      updateTimezoneClocks(document)
    })
    localizeTimes(document)
    markToday(document)
    updateTimezoneClocks(document)
    const warmup =
      typeof requestIdleCallback === 'function' && dateTimeFormatCache.size === 0 && document.querySelector('a[data-livecell-navigate]')
        ? requestIdleCallback((deadline) => {
            if (deadline.timeRemaining() >= 20 && dateTimeFormatCache.size === 0) getDateTimeFormatter(document.documentElement.lang)
          })
        : undefined
    const timer = typeof setInterval === 'function' ? setInterval(() => updateTimezoneClocks(document), 1000) : null
    return () => {
      dispose()
      if (warmup !== undefined) cancelIdleCallback(warmup)
      if (timer !== null) clearInterval(timer)
    }
  },
}

export function normalizeTimeZone(timeZone?: string): string | undefined {
  const trimmed = timeZone?.trim()
  if (!trimmed) return undefined
  return LEGACY_IANA_ALIASES[trimmed.toLowerCase()] ?? trimmed
}

export function localizeTimes(scope: ParentNode, timeZone?: string) {
  const elements = [...scope.querySelectorAll<HTMLTimeElement>(SELECTOR)]
  if (typeof HTMLTimeElement !== 'undefined' && scope instanceof HTMLTimeElement && scope.matches(SELECTOR)) elements.push(scope)
  if (elements.length === 0) return
  const locale = typeof document !== 'undefined' ? document.documentElement?.lang || '' : ''
  const nowMs = Date.now()
  for (const element of elements) {
    const elementTz = element.getAttribute(LOCAL_TZ)?.trim() || undefined
    const formatted = formatLocalTime(element.getAttribute('datetime') || '', element.getAttribute(LOCAL_TIME) || '', locale, elementTz ?? timeZone, nowMs)
    if (!formatted) continue
    if (element.textContent !== formatted.text) element.textContent = formatted.text
    if (typeof element.setAttribute === 'function' && element.getAttribute('title') !== formatted.title) {
      element.setAttribute('title', formatted.title)
    }
  }
}

const FORMATTER_CACHE_LIMIT = 64
const dateTimeFormatCache = new Map<string, Intl.DateTimeFormat>()
const relativeFormatCache = new Map<string, Intl.RelativeTimeFormat>()

const DATE_TIME_BASE: Intl.DateTimeFormatOptions & { hourCycle: 'h23'; numberingSystem: 'latn' } = {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
  numberingSystem: 'latn',
}

function getDateTimeFormatter(locale: string, timeZone?: string): Intl.DateTimeFormat {
  const normalized = normalizeTimeZone(timeZone)
  const key = `${locale}\0${normalized ?? ''}`
  const cached = dateTimeFormatCache.get(key)
  if (cached) return cached
  let formatter: Intl.DateTimeFormat
  if (normalized) {
    try {
      formatter = new Intl.DateTimeFormat(locale || undefined, { ...DATE_TIME_BASE, timeZone: normalized })
    } catch {
      // 非法 IANA 时区优雅降级为浏览器本地时区，不抛异常中断整页格式化。
      formatter = new Intl.DateTimeFormat(locale || undefined, DATE_TIME_BASE)
    }
  } else {
    formatter = new Intl.DateTimeFormat(locale || undefined, DATE_TIME_BASE)
  }
  if (dateTimeFormatCache.size >= FORMATTER_CACHE_LIMIT) dateTimeFormatCache.clear()
  dateTimeFormatCache.set(key, formatter)
  return formatter
}

function getRelativeFormatter(locale: string): Intl.RelativeTimeFormat | null {
  if (typeof Intl === 'undefined' || typeof Intl.RelativeTimeFormat !== 'function') return null
  const cached = relativeFormatCache.get(locale)
  if (cached) return cached
  try {
    const formatter = new Intl.RelativeTimeFormat(locale || undefined, { numeric: 'auto' })
    if (relativeFormatCache.size >= FORMATTER_CACHE_LIMIT) relativeFormatCache.clear()
    relativeFormatCache.set(locale, formatter)
    return formatter
  } catch {
    return null
  }
}

function formatParts(instant: Date, locale: string, timeZone?: string): Intl.DateTimeFormatPart[] {
  return getDateTimeFormatter(locale, timeZone).formatToParts(instant)
}

function formatRelative(instant: Date, locale: string, nowMs: number): string {
  const diffSec = Math.round((instant.getTime() - nowMs) / 1000)
  const absSec = Math.abs(diffSec)
  const units: Array<[Intl.RelativeTimeFormatUnit, number]> = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
    ['second', 1],
  ]
  const [unit, divisor] = units.find(([, size]) => absSec >= size) ?? ['second', 1]
  const value = Math.trunc(diffSec / divisor)
  const formatter = getRelativeFormatter(locale)
  if (formatter) {
    try {
      return formatter.format(value, unit)
    } catch {
      // 回退为无 locale 默认格式。
    }
  }
  const suffix = unit[0]
  return value >= 0 ? `+${value}${suffix}` : `${value}${suffix}`
}

function parseZonedInstant(datetime: string): { instant: Date; hasSeconds: boolean } | null {
  const match = ZONED.exec(datetime.trim())
  if (!match) return null
  const instant = new Date(`${match[1]}T${match[2]}${match[3] ?? ''}${match[4] ?? ''}${match[5].toUpperCase()}`)
  if (Number.isNaN(instant.getTime())) return null
  return { instant, hasSeconds: Boolean(match[3]) }
}

function formatUtcOffset(offsetMinutes: number): string {
  const sign = offsetMinutes < 0 ? '-' : '+'
  const abs = Math.abs(offsetMinutes)
  const hours = String(Math.floor(abs / 60)).padStart(2, '0')
  const mins = String(abs % 60).padStart(2, '0')
  return `UTC${sign}${hours}:${mins}`
}

function formatWallAndTitle(instant: Date, locale: string, timeZone?: string) {
  const parts = formatParts(instant, locale, timeZone)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find((candidate) => candidate.type === type)?.value ?? ''
  const year = part('year')
  const month = part('month')
  const day = part('day')
  const hour = part('hour')
  const minute = part('minute')
  const second = part('second')
  const date = `${year}-${month}-${day}`
  const wallUtcMs = Date.UTC(Number(year), Number(month) - 1, Number(day), Number(hour), Number(minute), Number(second))
  const instantSecMs = Math.floor(instant.getTime() / 1000) * 1000
  const offsetMinutes = Math.round((wallUtcMs - instantSecMs) / 60_000)
  const title = `${date} ${hour}:${minute}:${second} ${formatUtcOffset(offsetMinutes)}`
  return { date, hour, minute, second, title }
}

function formatLocalTime(datetime: string, style: string, locale: string, timeZone?: string, nowMs = Date.now()): { text: string; title: string } | null {
  const parsed = parseZonedInstant(datetime)
  if (!parsed) return null
  const { instant, hasSeconds } = parsed
  const wall = formatWallAndTitle(instant, locale, timeZone)
  if (style === 'relative') {
    return { text: formatRelative(instant, locale, nowMs), title: wall.title }
  }
  if (style === 'date') {
    return { text: wall.date, title: wall.title }
  }
  if (style === 'datetime-ms') {
    const ms = String(instant.getUTCMilliseconds()).padStart(3, '0')
    return { text: `${wall.date} ${wall.hour}:${wall.minute}:${wall.second}.${ms}`, title: wall.title }
  }
  const seconds = hasSeconds ? `:${wall.second}` : ''
  return { text: `${wall.date} ${wall.hour}:${wall.minute}${seconds}`, title: wall.title }
}

// 与服务端的 `YYYY-MM-DD HH:mm:ss` 同形，原文不带秒时也不写秒，`datetime-ms` 保留毫秒，`date` 只写日期，`relative` 输出相对时间。
export function localTimeText(datetime: string, style: string, locale: string, timeZone?: string, nowMs = Date.now()): string | null {
  return formatLocalTime(datetime, style, locale, timeZone, nowMs)?.text ?? null
}

// 悬停 title 与服务端 `TimeDisplay` 100% 同口径：`YYYY-MM-DD HH:mm:ss UTC±HH:MM`。
export function localTimeTitle(datetime: string, locale: string, timeZone?: string): string | null {
  const parsed = parseZonedInstant(datetime)
  if (!parsed) return null
  return formatWallAndTitle(parsed.instant, locale, timeZone).title
}

export function formatFullDateTime(instant: Date, locale: string, timeZone?: string): string {
  const parts = formatParts(instant, locale, timeZone)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find((candidate) => candidate.type === type)?.value ?? ''
  return `${part('year')}-${part('month')}-${part('day')} ${part('hour')}:${part('minute')}:${part('second')}`
}

function detectBrowserTimeZone(override?: string): string | undefined {
  if (override !== undefined) return normalizeTimeZone(override)
  try {
    return normalizeTimeZone(Intl.DateTimeFormat().resolvedOptions().timeZone)
  } catch {
    return undefined
  }
}

function resolveLocalZoneLabel(root: Element | null, localTz: string): string {
  if (root) {
    for (const opt of root.querySelectorAll<HTMLElement>('[data-kxed-timezone-option]')) {
      const iana = normalizeTimeZone(opt.getAttribute('data-kxed-timezone-option') || '')
      if (iana && iana === localTz) {
        const label = (opt.querySelector('.kxed-menu-label')?.textContent ?? opt.textContent ?? '').trim()
        if (label) return label
      }
    }
  }
  return localTz
}

export function updateTimezoneClocks(scope: ParentNode = document, nowMs = Date.now(), browserTimeZone?: string) {
  if (!scope || typeof scope.querySelectorAll !== 'function') return
  const clocks = [...scope.querySelectorAll<HTMLTimeElement>(TZ_CLOCK_SELECTOR)]
  if (typeof HTMLTimeElement !== 'undefined' && scope instanceof HTMLTimeElement && scope.matches(TZ_CLOCK_SELECTOR)) {
    clocks.push(scope)
  }
  if (clocks.length === 0) return

  const instant = new Date(nowMs)
  if (Number.isNaN(instant.getTime())) return
  const locale = typeof document !== 'undefined' ? document.documentElement?.lang || '' : ''
  const localTz = detectBrowserTimeZone(browserTimeZone)

  for (const clock of clocks) {
    const selectedTz = normalizeTimeZone(clock.getAttribute(TZ_ATTR) || undefined)
    const primaryText = formatFullDateTime(instant, locale, selectedTz)
    if (clock.textContent !== primaryText) clock.textContent = primaryText

    const trigger = typeof clock.closest === 'function' ? clock.closest('.kxed-timezone-switch-trigger') : null
    const localRow = trigger?.querySelector<HTMLElement>(TZ_LOCAL_ROW) ?? null
    if (!trigger || !localRow) continue

    const isDifferent = Boolean(selectedTz && localTz && selectedTz !== localTz)
    if (!isDifferent) {
      localRow.hidden = true
      trigger.removeAttribute(TZ_DUAL_ATTR)
      continue
    }

    localRow.hidden = false
    trigger.setAttribute(TZ_DUAL_ATTR, 'true')
    const root = typeof trigger.closest === 'function' ? trigger.closest('.kxed-timezone-switch') : null
    const localLabel = resolveLocalZoneLabel(root, localTz!)
    const localNameEl = localRow.querySelector<HTMLElement>(TZ_LOCAL_NAME)
    if (localNameEl && localNameEl.textContent !== localLabel) localNameEl.textContent = localLabel
    const localClockEl = localRow.querySelector<HTMLElement>(TZ_LOCAL_CLOCK)
    const localText = formatFullDateTime(instant, locale, localTz)
    if (localClockEl && localClockEl.textContent !== localText) localClockEl.textContent = localText
  }
}
