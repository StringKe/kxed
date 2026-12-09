import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { localizeTimes, localTimeText, normalizeTimeZone } from '../extensions/local-time.ts'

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
  const localExpected = localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US')
  assert.equal(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Not/A_Timezone'), localExpected)
  assert.equal(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', '   '), localExpected)
})

test('localizeTimes respects per-element data-livecell-tz and gracefully falls back on invalid zones', () => {
  const makeTime = (attrs, textContent = '') => ({
    textContent,
    getAttribute: (name) => (name in attrs ? attrs[name] : null),
    matches: () => true,
  })
  const tokyo = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime', 'data-livecell-tz': 'Asia/Tokyo' })
  const ny = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'date', 'data-livecell-tz': 'America/New_York' })
  const broken = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime', 'data-livecell-tz': 'Invalid/Zone' })
  const fallback = makeTime({ datetime: '2026-10-19T03:28:05Z', 'data-livecell-local-time': 'datetime' })

  vi.stubGlobal('document', { documentElement: { lang: 'en-US' } })
  try {
    localizeTimes({ querySelectorAll: () => [tokyo, ny, broken, fallback] }, 'UTC')
    assert.equal(tokyo.textContent, '2026-10-19 12:28:05')
    assert.equal(ny.textContent, '2026-10-18')
    assert.equal(broken.textContent, localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US'))
    assert.equal(fallback.textContent, '2026-10-19 03:28:05')
  } finally {
    vi.unstubAllGlobals()
  }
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
  assert.equal(
    localTimeText('2026-12-09T16:26:05.142678Z', 'datetime-ms', 'zh-CN', 'Asia/Dubai'),
    '2026-12-09 20:26:05.142',
  )
  assert.equal(
    localTimeText('2026-12-09T16:26:00.007Z', 'datetime-ms', 'en-US', 'Asia/Dubai'),
    '2026-12-09 20:26:00.007',
  )
})
