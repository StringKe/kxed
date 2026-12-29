import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { formatLocalTime, localizeTimes, normalizeTimeZone } from '../local-time'

const localTimeText = (...args) => formatLocalTime(...args)?.text ?? null
const localTimeTitle = (datetime, locale, timeZone) => formatLocalTime(datetime, 'datetime', locale, timeZone).title

test('zoned instants are rewritten in the viewer time zone with the server text shape', () => {
  assert.equal(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Asia/Shanghai'), '2026-10-19 11:28:05')
  assert.equal(localTimeText('2026-10-19T03:28Z', 'datetime', 'zh-CN', 'Asia/Shanghai'), '2026-10-19 11:28')
  assert.equal(localTimeText('2026-10-19 20:00:00+00:00', 'datetime', 'en-US', 'Asia/Shanghai'), '2026-10-20 04:00:00')
  assert.equal(localTimeText('2026-10-19T20:00:00.250-05:00', 'datetime', 'en-US', 'UTC'), '2026-10-20 01:00:00')
})

test('date style keeps only the viewer-local calendar date', () => {
  assert.equal(localTimeText('2026-10-19T20:00:00Z', 'date', 'zh-CN', 'Asia/Shanghai'), '2026-10-20')
})

test('naive or malformed values keep the server text', () => {
  for (const value of ['2026-10-19T03:28:05', '2026-10-19', '', 'yesterday', '2026-13-40T99:99:99Z']) {
    assert.equal(localTimeText(value, 'datetime', 'en-US', 'Asia/Shanghai'), null, value)
  }
})

test('invalid IANA time zone falls back to local time without throwing', () => {
  for (const instant of ['2026-10-19T03:28:05Z', '2024-02-29T23:59:59Z', '2026-01-01T00:00:00Z']) {
    for (const locale of ['en-US', 'zh-CN']) {
      const localExpected = localTimeText(instant, 'datetime', locale)
      for (const zone of ['Not/A_Timezone', '   ', '']) assert.equal(localTimeText(instant, 'datetime', locale, zone), localExpected)
    }
  }
})

test('localizeTimes respects per-element data-livecell-tz, syncs UTC±HH:MM title, and falls back on invalid zones', () => {
  const makeTime = (attrs, textContent = '') => {
    const store = { ...attrs }
    return {
      textContent,
      getAttribute: (name) => (name in store ? store[name] : null),
      setAttribute: (name, value) => {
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
    localizeTimes({ querySelectorAll: () => [dubai, tokyo, ny, broken, fallback] }, 'UTC')
    assert.equal(dubai.textContent, '2026-12-12 03:03:55.142')
    assert.equal(dubai.getAttribute('title'), '2026-12-12 03:03:55 UTC+04:00')
    assert.equal(tokyo.textContent, '2026-10-19 12:28:05')
    assert.equal(tokyo.getAttribute('title'), '2026-10-19 12:28:05 UTC+09:00')
    assert.equal(ny.textContent, '2026-10-18')
    assert.equal(ny.getAttribute('title'), '2026-10-18 23:28:05 UTC-04:00')
    assert.equal(broken.textContent, localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US'))
    assert.equal(broken.getAttribute('title'), localTimeTitle('2026-10-19T03:28:05Z', 'en-US'))
    assert.equal(fallback.textContent, '2026-10-19 03:28:05')
    assert.equal(fallback.getAttribute('title'), '2026-10-19 03:28:05 UTC+00:00')
  } finally {
    vi.unstubAllGlobals()
  }
})

test('the title formats business wall time with UTC±HH:MM offset across zones', () => {
  assert.equal(localTimeTitle('2026-12-11T23:03:55Z', 'zh-CN', 'Asia/Dubai'), '2026-12-12 03:03:55 UTC+04:00')
  assert.equal(localTimeTitle('2026-12-11T23:03:55Z', 'en-US', 'UTC'), '2026-12-11 23:03:55 UTC+00:00')
  assert.equal(localTimeTitle('2026-09-05T11:22:33Z', 'en-US', 'Asia/Calcutta'), '2026-09-05 16:52:33 UTC+05:30')
  assert.equal(localTimeTitle('2026-09-05T11:22:33Z', 'en-US', 'America/Sao_Paulo'), '2026-09-05 08:22:33 UTC-03:00')
  assert.equal(localTimeTitle('2026-10-19T10:42Z', 'en-US', 'Asia/Dubai'), '2026-10-19 14:42:00 UTC+04:00')
})

test('legacy IANA aliases normalize consistently and relative style formats human diffs', () => {
  assert.equal(normalizeTimeZone('Asia/Calcutta'), 'Asia/Kolkata')
  assert.equal(normalizeTimeZone('asia/saigon'), 'Asia/Ho_Chi_Minh')
  assert.equal(normalizeTimeZone('Asia/Katmandu'), 'Asia/Kathmandu')
  assert.equal(normalizeTimeZone('US/Eastern'), 'America/New_York')
  assert.equal(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Asia/Calcutta'), '2026-10-19 08:58:05')

  const nowMs = Date.parse('2026-10-19T04:00:00Z')
  assert.equal(localTimeText('2026-10-19T03:55:00Z', 'relative', 'en-US', 'UTC', nowMs), '5 minutes ago')
  assert.equal(localTimeText('2026-10-19T06:00:00Z', 'relative', 'en-US', 'UTC', nowMs), 'in 2 hours')
})

test('datetime-ms preserves real seconds and milliseconds in viewer time zone', () => {
  assert.equal(localTimeText('2026-12-09T16:26:05.142678Z', 'datetime-ms', 'zh-CN', 'Asia/Dubai'), '2026-12-09 20:26:05.142')
  assert.equal(localTimeText('2026-12-09T16:26:00.007Z', 'datetime-ms', 'en-US', 'Asia/Dubai'), '2026-12-09 20:26:00.007')
})
