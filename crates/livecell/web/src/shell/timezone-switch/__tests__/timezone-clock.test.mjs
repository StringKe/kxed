import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { formatFullDateTime } from '#components/time-display'
import { updateTimezoneClocks } from '../timezone-clock'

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
