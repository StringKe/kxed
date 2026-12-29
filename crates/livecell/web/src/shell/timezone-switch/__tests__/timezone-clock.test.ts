import { expect, it, vi } from 'vite-plus/test'
import { formatFullDateTime } from '#components/time-display'
import { fake } from '#tests/fake'
import { updateTimezoneClocks } from '../timezone-clock'

function makeTimezoneSwitchMock(selectedTz: string, options: { iana: string; label: string }[] = []) {
  const attrs = new Map<string, string>()
  const localNameEl = { textContent: '' }
  const localClockEl = { textContent: '' }
  const localRow = {
    hidden: true,
    querySelector: (sel: string) => {
      if (sel === '[data-kxed-tz-local-name]') return localNameEl
      if (sel === '[data-kxed-tz-local-clock]') return localClockEl
      return null
    },
  }
  const optionEls = options.map(({ iana, label }) => ({
    getAttribute: (name: string) => (name === 'data-kxed-timezone-option' ? iana : null),
    querySelector: (sel: string) => (sel === '.kxed-menu-label' ? { textContent: label } : null),
    textContent: label,
  }))
  const root = {
    querySelectorAll: (sel: string) => (sel === '[data-kxed-timezone-option]' ? optionEls : []),
  }
  const trigger = {
    querySelector: (sel: string) => (sel === '[data-kxed-tz-local]' ? localRow : null),
    closest: (sel: string) => (sel === '.kxed-timezone-switch' ? root : null),
    setAttribute: (name: string, value: string) => attrs.set(name, value),
    removeAttribute: (name: string) => attrs.delete(name),
    getAttribute: (name: string) => attrs.get(name) ?? null,
  }
  const clock = {
    textContent: '',
    getAttribute: (name: string) => (name === 'data-kxed-timezone' ? selectedTz : null),
    closest: (sel: string) => (sel === '.kxed-timezone-switch-trigger' ? trigger : null),
  }
  const scope = fake<ParentNode>({
    querySelectorAll: (sel: string) => (sel === 'time[data-kxed-tz-clock]' ? [clock] : []),
  })
  return { scope, clock, trigger, localRow, localNameEl, localClockEl }
}

it('所选时区与浏览器时区一致时，updateTimezoneClocks 只显示一行并按秒走时', () => {
  const { scope, clock, trigger, localRow } = makeTimezoneSwitchMock('Asia/Dubai', [{ iana: 'Asia/Dubai', label: '迪拜 GST' }])
  vi.stubGlobal('document', { documentElement: { lang: 'zh-CN' } })
  try {
    const t1 = Date.parse('2026-12-10T13:55:01Z')
    updateTimezoneClocks(scope, t1, 'Asia/Dubai')
    expect(clock.textContent).toBe('2026-12-10 17:55:01')
    expect(localRow.hidden).toBe(true)
    expect(trigger.getAttribute('data-kxed-tz-dual')).toBe(null)

    const t2 = Date.parse('2026-12-10T13:55:02Z')
    updateTimezoneClocks(scope, t2, 'Asia/Dubai')
    expect(clock.textContent).toBe('2026-12-10 17:55:02')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('所选时区与浏览器时区不同时，updateTimezoneClocks 换成紧凑的两行对照', () => {
  const { scope, clock, trigger, localRow, localNameEl, localClockEl } = makeTimezoneSwitchMock('Asia/Kolkata', [
    { iana: 'Asia/Kolkata', label: '印度 IST' },
    { iana: 'Asia/Dubai', label: '迪拜 GST' },
  ])
  vi.stubGlobal('document', { documentElement: { lang: 'zh-CN' } })
  try {
    const now = Date.parse('2026-12-10T13:55:09Z')
    updateTimezoneClocks(scope, now, 'Asia/Dubai')
    expect(clock.textContent).toBe('2026-12-10 19:25:09')
    expect(localRow.hidden).toBe(false)
    expect(trigger.getAttribute('data-kxed-tz-dual')).toBe('true')
    expect(localNameEl.textContent).toBe('迪拜 GST')
    expect(localClockEl.textContent).toBe('2026-12-10 17:55:09')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('updateTimezoneClocks 把旧 IANA 别名视为同一时区，本地时区不在菜单里时显示 IANA id', () => {
  vi.stubGlobal('document', { documentElement: { lang: 'en-US' } })
  try {
    const now = Date.parse('2026-12-10T13:55:09Z')
    const sameAlias = makeTimezoneSwitchMock('Asia/Kolkata')
    updateTimezoneClocks(sameAlias.scope, now, 'Asia/Calcutta')
    expect(sameAlias.localRow.hidden).toBe(true)
    expect(sameAlias.trigger.getAttribute('data-kxed-tz-dual')).toBe(null)

    const unlistedLocal = makeTimezoneSwitchMock('America/New_York', [{ iana: 'America/New_York', label: 'New York' }])
    updateTimezoneClocks(unlistedLocal.scope, now, 'Asia/Dubai')
    expect(unlistedLocal.localRow.hidden).toBe(false)
    expect(unlistedLocal.localNameEl.textContent).toBe('Asia/Dubai')
    expect(unlistedLocal.localClockEl.textContent).toBe(formatFullDateTime(new Date(now), 'en-US', 'Asia/Dubai'))
  } finally {
    vi.unstubAllGlobals()
  }
})
