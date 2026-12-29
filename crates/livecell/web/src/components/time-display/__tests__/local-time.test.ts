import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { formatLocalTime, localizeTimes, normalizeTimeZone } from '../local-time'

const localTimeText = (...args: Parameters<typeof formatLocalTime>) => formatLocalTime(...args)?.text ?? null
const localTimeTitle = (datetime: string, locale: string, timeZone?: string) => defined(formatLocalTime(datetime, 'datetime', locale, timeZone), '时刻').title

it('带时区的时刻按查看者时区改写，格式与服务端文本一致', () => {
  expect(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Asia/Shanghai')).toBe('2026-10-19 11:28:05')
  expect(localTimeText('2026-10-19T03:28Z', 'datetime', 'zh-CN', 'Asia/Shanghai')).toBe('2026-10-19 11:28')
  expect(localTimeText('2026-10-19 20:00:00+00:00', 'datetime', 'en-US', 'Asia/Shanghai')).toBe('2026-10-20 04:00:00')
  expect(localTimeText('2026-10-19T20:00:00.250-05:00', 'datetime', 'en-US', 'UTC')).toBe('2026-10-20 01:00:00')
})

it('date 样式只保留查看者本地的日期', () => {
  expect(localTimeText('2026-10-19T20:00:00Z', 'date', 'zh-CN', 'Asia/Shanghai')).toBe('2026-10-20')
})

it('不带时区或格式错误的值保留服务端文本', () => {
  for (const value of ['2026-10-19T03:28:05', '2026-10-19', '', 'yesterday', '2026-13-40T99:99:99Z']) {
    expect(localTimeText(value, 'datetime', 'en-US', 'Asia/Shanghai'), value).toBe(null)
  }
})

it('IANA 时区无效时回退到本地时间，不抛错', () => {
  for (const instant of ['2026-10-19T03:28:05Z', '2024-02-29T23:59:59Z', '2026-01-01T00:00:00Z']) {
    for (const locale of ['en-US', 'zh-CN']) {
      const localExpected = localTimeText(instant, 'datetime', locale)
      for (const zone of ['Not/A_Timezone', '   ', '']) expect(localTimeText(instant, 'datetime', locale, zone)).toBe(localExpected)
    }
  }
})

it('localizeTimes 按元素的 data-livecell-tz 改写，同步 UTC±HH:MM title，时区无效时回退', () => {
  const makeTime = (attrs: Record<string, string>, textContent = '') => {
    const store = { ...attrs }
    return {
      textContent,
      getAttribute: (name: string) => (name in store ? store[name] : null),
      setAttribute: (name: string, value: string) => {
        store[name] = value
      },
      matches: () => true,
    }
  }
  const dubai = makeTime({
    datetime: '2026-12-11T23:03:55.142Z',
    'data-livecell-local-time': 'datetime-ms',
    'data-livecell-tz': 'Asia/Dubai',
    title: '2026-12-11 23:03:55 UTC',
  })
  const tokyo = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime', 'data-livecell-tz': 'Asia/Tokyo' })
  const ny = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'date', 'data-livecell-tz': 'America/New_York' })
  const broken = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime', 'data-livecell-tz': 'Invalid/Zone' })
  const fallback = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime' })

  vi.stubGlobal('document', { documentElement: { lang: 'en-US' } })
  try {
    localizeTimes(fake<ParentNode>({ querySelectorAll: () => [dubai, tokyo, ny, broken, fallback] }), 'UTC')
    expect(dubai.textContent).toBe('2026-12-12 03:03:55.142')
    expect(dubai.getAttribute('title')).toBe('2026-12-12 03:03:55 UTC+04:00')
    expect(tokyo.textContent).toBe('2026-10-19 12:28:05')
    expect(tokyo.getAttribute('title')).toBe('2026-10-19 12:28:05 UTC+09:00')
    expect(ny.textContent).toBe('2026-10-18')
    expect(ny.getAttribute('title')).toBe('2026-10-18 23:28:05 UTC-04:00')
    expect(broken.textContent).toBe(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US'))
    expect(broken.getAttribute('title')).toBe(localTimeTitle('2026-10-19T03:28:05Z', 'en-US'))
    expect(fallback.textContent).toBe('2026-10-19 03:28:05')
    expect(fallback.getAttribute('title')).toBe('2026-10-19 03:28:05 UTC+00:00')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('title 在各时区下用业务墙钟时间加 UTC±HH:MM 偏移', () => {
  expect(localTimeTitle('2026-12-11T23:03:55Z', 'zh-CN', 'Asia/Dubai')).toBe('2026-12-12 03:03:55 UTC+04:00')
  expect(localTimeTitle('2026-12-11T23:03:55Z', 'en-US', 'UTC')).toBe('2026-12-11 23:03:55 UTC+00:00')
  expect(localTimeTitle('2026-09-05T11:22:33Z', 'en-US', 'Asia/Calcutta')).toBe('2026-09-05 16:52:33 UTC+05:30')
  expect(localTimeTitle('2026-09-05T11:22:33Z', 'en-US', 'America/Sao_Paulo')).toBe('2026-09-05 08:22:33 UTC-03:00')
  expect(localTimeTitle('2026-10-19T10:42Z', 'en-US', 'Asia/Dubai')).toBe('2026-10-19 14:42:00 UTC+04:00')
})

it('旧的 IANA 别名归一到现名，relative 样式输出人读的时间差', () => {
  expect(normalizeTimeZone('Asia/Calcutta')).toBe('Asia/Kolkata')
  expect(normalizeTimeZone('asia/saigon')).toBe('Asia/Ho_Chi_Minh')
  expect(normalizeTimeZone('Asia/Katmandu')).toBe('Asia/Kathmandu')
  expect(normalizeTimeZone('US/Eastern')).toBe('America/New_York')
  expect(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Asia/Calcutta')).toBe('2026-10-19 08:58:05')

  const nowMs = Date.parse('2026-10-19T04:00:00Z')
  expect(localTimeText('2026-10-19T03:55:00Z', 'relative', 'en-US', 'UTC', nowMs)).toBe('5 minutes ago')
  expect(localTimeText('2026-10-19T06:00:00Z', 'relative', 'en-US', 'UTC', nowMs)).toBe('in 2 hours')
})

it('datetime-ms 在查看者时区保留实际的秒与毫秒', () => {
  expect(localTimeText('2026-12-09T16:26:05.142678Z', 'datetime-ms', 'zh-CN', 'Asia/Dubai')).toBe('2026-12-09 20:26:05.142')
  expect(localTimeText('2026-12-09T16:26:00.007Z', 'datetime-ms', 'en-US', 'Asia/Dubai')).toBe('2026-12-09 20:26:00.007')
})
