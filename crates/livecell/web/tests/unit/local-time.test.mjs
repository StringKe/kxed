import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { formatFullDateTime, localizeTimes, localTimeText, localTimeTitle, normalizeTimeZone, updateTimezoneClocks } from '../../src/extensions/local-time.ts'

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

test('localTimeTitle formats business wall time with UTC±HH:MM offset across zones', () => {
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

function makeTimezoneSwitchMock(selectedTz, options = []) {
  const attrs = new Map()
  const localNameEl = { textContent: '' }
  const localClockEl = { textContent: '' }
  const localRow = {
    hidden: true,
    querySelector: (sel) => {
      if (sel === '[data-kxed-tz-local-name]') return localNameEl
      if (sel === '[data-kxed-tz-local-clock]') return localClockEl
      return null
    },
  }
  const optionEls = options.map(({ iana, label }) => ({
    getAttribute: (name) => (name === 'data-kxed-timezone-option' ? iana : null),
    querySelector: (sel) => (sel === '.kxed-menu-label' ? { textContent: label } : null),
    textContent: label,
  }))
  const root = {
    querySelectorAll: (sel) => (sel === '[data-kxed-timezone-option]' ? optionEls : []),
  }
  const trigger = {
    querySelector: (sel) => (sel === '[data-kxed-tz-local]' ? localRow : null),
    closest: (sel) => (sel === '.kxed-timezone-switch' ? root : null),
    setAttribute: (name, value) => attrs.set(name, value),
    removeAttribute: (name) => attrs.delete(name),
    getAttribute: (name) => attrs.get(name) ?? null,
  }
  const clock = {
    textContent: '',
    getAttribute: (name) => (name === 'data-kxed-timezone' ? selectedTz : null),
    closest: (sel) => (sel === '.kxed-timezone-switch-trigger' ? trigger : null),
  }
  const scope = {
    querySelectorAll: (sel) => (sel === 'time[data-kxed-tz-clock]' ? [clock] : []),
  }
  return { scope, clock, trigger, localRow, localNameEl, localClockEl }
}

test('updateTimezoneClocks keeps single line with live seconds when selected timezone matches browser timezone', () => {
  const { scope, clock, trigger, localRow } = makeTimezoneSwitchMock('Asia/Dubai', [{ iana: 'Asia/Dubai', label: '迪拜 GST' }])
  vi.stubGlobal('document', { documentElement: { lang: 'zh-CN' } })
  try {
    const t1 = Date.parse('2026-12-10T13:55:01Z')
    updateTimezoneClocks(scope, t1, 'Asia/Dubai')
    assert.equal(clock.textContent, '2026-12-10 17:55:01')
    assert.equal(localRow.hidden, true)
    assert.equal(trigger.getAttribute('data-kxed-tz-dual'), null)

    const t2 = Date.parse('2026-12-10T13:55:02Z')
    updateTimezoneClocks(scope, t2, 'Asia/Dubai')
    assert.equal(clock.textContent, '2026-12-10 17:55:02')
  } finally {
    vi.unstubAllGlobals()
  }
})

test('updateTimezoneClocks switches to compact two-line comparison when selected timezone differs from browser timezone', () => {
  const { scope, clock, trigger, localRow, localNameEl, localClockEl } = makeTimezoneSwitchMock('Asia/Kolkata', [
    { iana: 'Asia/Kolkata', label: '印度 IST' },
    { iana: 'Asia/Dubai', label: '迪拜 GST' },
  ])
  vi.stubGlobal('document', { documentElement: { lang: 'zh-CN' } })
  try {
    const now = Date.parse('2026-12-10T13:55:09Z')
    updateTimezoneClocks(scope, now, 'Asia/Dubai')
    assert.equal(clock.textContent, '2026-12-10 19:25:09')
    assert.equal(localRow.hidden, false)
    assert.equal(trigger.getAttribute('data-kxed-tz-dual'), 'true')
    assert.equal(localNameEl.textContent, '迪拜 GST')
    assert.equal(localClockEl.textContent, '2026-12-10 17:55:09')
  } finally {
    vi.unstubAllGlobals()
  }
})

test('updateTimezoneClocks treats legacy IANA aliases as same timezone and falls back to IANA id when local zone is not in menu', () => {
  vi.stubGlobal('document', { documentElement: { lang: 'en-US' } })
  try {
    const now = Date.parse('2026-12-10T13:55:09Z')
    const sameAlias = makeTimezoneSwitchMock('Asia/Kolkata')
    updateTimezoneClocks(sameAlias.scope, now, 'Asia/Calcutta')
    assert.equal(sameAlias.localRow.hidden, true)
    assert.equal(sameAlias.trigger.getAttribute('data-kxed-tz-dual'), null)

    const unlistedLocal = makeTimezoneSwitchMock('America/New_York', [{ iana: 'America/New_York', label: 'New York' }])
    updateTimezoneClocks(unlistedLocal.scope, now, 'Asia/Dubai')
    assert.equal(unlistedLocal.localRow.hidden, false)
    assert.equal(unlistedLocal.localNameEl.textContent, 'Asia/Dubai')
    assert.equal(unlistedLocal.localClockEl.textContent, formatFullDateTime(new Date(now), 'en-US', 'Asia/Dubai'))
  } finally {
    vi.unstubAllGlobals()
  }
})
