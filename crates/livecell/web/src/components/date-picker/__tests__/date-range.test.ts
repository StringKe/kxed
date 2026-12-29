import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { dateRangePlugin, joinRange, pickRangeDate } from '../date-range'
import { monthDays, shiftYearMonth } from '../date-range-calendar'

class MiniElement {
  tagName: string
  dataset: Record<string, string>
  attributes: Record<string, string> = {}
  className = ''
  children: MiniElement[] = []
  parentElement: MiniElement | null = null
  value = ''
  disabled = false
  readOnly = false
  text = ''
  events: string[] = []
  classes = new Set<string>()
  classList = {
    contains: (name: string) => this.classes.has(name),
    toggle: (name: string, on: boolean) => (on ? this.classes.add(name) : this.classes.delete(name)),
  }
  // 停靠点由组件写 tabIndex；declare 不生成字段，没写过就仍然是 undefined。
  declare tabIndex?: number

  constructor(tagName: string, dataset: Record<string, string> = {}) {
    this.tagName = tagName.toUpperCase()
    this.dataset = { ...dataset }
  }
  get textContent() {
    return this.text
  }
  // 与 DOM 一致：写 textContent 换掉全部子节点，翻月重铺日格时旧格随之移除。
  set textContent(value: string) {
    this.text = String(value)
    this.children = []
  }
  append(...nodes: MiniElement[]) {
    for (const node of nodes) {
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  setAttribute(name: string, value: unknown) {
    this.attributes[name] = String(value)
    if (name.startsWith('data-')) {
      const key = name.slice(5).replace(/-([a-z])/g, (_, ch: string) => ch.toUpperCase())
      this.dataset[key] = String(value)
    }
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  removeAttribute(name: string) {
    delete this.attributes[name]
  }
  matches(selector: string) {
    if (selector === '.kxed-calendar-grid') return this.className.split(/\s+/).includes('kxed-calendar-grid')
    const match = selector.match(/^(\w*)\[([\w-]+)(?:="([^"]*)")?\]$/)
    if (!match) return false
    const [, tag, attr, expected] = match
    if (tag && tag.toUpperCase() !== this.tagName) return false
    const key = attr.startsWith('data-') ? attr.slice(5).replace(/-([a-z])/g, (_, ch: string) => ch.toUpperCase()) : null
    const val = key ? this.dataset[key] : this.attributes[attr]
    if (val === undefined) return false
    return expected === undefined || val === expected
  }
  closest(selector: string): MiniElement | null {
    if (this.matches(selector)) return this
    return this.parentElement?.closest(selector) ?? null
  }
  descendants(): MiniElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((el) => el.matches(selector))
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  dispatchEvent(event: Event) {
    this.events.push(event.type)
    return true
  }
}

function mountRange(options: { month?: string; min?: string; max?: string } = {}) {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag: string) => new MiniElement(tag) })
  let handler: KxedDirectiveHandler = () => {}
  let registeredEvents: string[] = []
  dateRangePlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        if (name === 'date-range') {
          registeredEvents = events
          handler = callback
        }
        return () => {}
      },
    }),
  )
  const root = new MiniElement('div', {
    livecellDateRange: '',
    kxedRangeMonth: options.month ?? '2026-02',
    kxedRangeMonths: JSON.stringify(['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']),
    kxedFirstDay: '1',
    ...(options.min ? { kxedRangeMin: options.min } : {}),
    ...(options.max ? { kxedRangeMax: options.max } : {}),
  })
  const start = new MiniElement('input', { kxedRangePart: 'start' })
  const end = new MiniElement('input', { kxedRangePart: 'end' })
  const carrier = new MiniElement('input', { kxedCarrier: '' })
  const prev = new MiniElement('button', { kxedRangeNav: '-1' })
  const next = new MiniElement('button', { kxedRangeNav: '1' })
  const title = new MiniElement('span', { kxedRangeTitle: '' })
  const grid = new MiniElement('table')
  grid.className = 'kxed-calendar-grid'
  const body = new MiniElement('tbody', { kxedRangeBody: '' })
  const clear = new MiniElement('button', { kxedRangeClear: '' })
  const startText = new MiniElement('span', { kxedRangeText: 'start', kxedPlaceholder: 'Start' })
  const endText = new MiniElement('span', { kxedRangeText: 'end', kxedPlaceholder: 'End' })
  grid.append(body)
  root.append(startText, endText, start, end, carrier, prev, next, title, grid, clear)
  const fire = (target: MiniElement, type: string, extra = {}) => handler(fake<HTMLElement>(root), fake<Event>({ type, target, ...extra }), '')
  // 借一次翻月再翻回铺出当月日格按钮。
  fire(next, 'click')
  fire(prev, 'click')
  return { root, start, end, startText, endText, carrier, prev, next, title, body, clear, registeredEvents, fire }
}

it('辅助纯函数能按月偏移、生成日期网格，两次点选的范围按先后排序', () => {
  expect(joinRange('2026-02-05', '2026-02-10')).toBe('2026-02-05/2026-02-10')
  expect(joinRange('', '')).toBe('')
  expect(shiftYearMonth('2026-12', 1).key).toBe('2027-01')
  expect(shiftYearMonth('2026-01', -1).key).toBe('2025-12')
  const feb = monthDays(2026, 2, 1)
  expect(feb.filter((iso) => defined(iso, '日期').startsWith('2026-02')).length).toBe(28)
  expect(feb[0], '周用相邻月份的日期补齐').toBe('2026-01-26')
  expect(feb.length % 7).toBe(0)

  const first = defined(pickRangeDate({ start: '', end: '', picking: false, disableStart: false, disableEnd: false }, '2026-02-15'), '首次点选')
  expect(first).toStrictEqual({ start: '2026-02-15', end: '', picking: true })
  const reversed = pickRangeDate({ ...first, disableStart: false, disableEnd: false }, '2026-02-05')
  expect(reversed).toStrictEqual({ start: '2026-02-05', end: '2026-02-15', picking: false })
})

it('点击范围日历能翻月、选出排好序的范围并高亮日格', () => {
  const { root, start, end, startText, endText, carrier, next, title, registeredEvents, fire } = mountRange({
    month: '2026-02',
    min: '2026-02-05',
    max: '2026-03-20',
  })
  expect(registeredEvents).toStrictEqual(['input', 'change', 'click', 'pointerover', 'pointerout', 'focusin', 'focusout'])
  expect(title.textContent).toBe('Feb 2026')
  const day = (iso: string) => defined(root.querySelector(`button[data-kxed-range-date="${iso}"]`), iso)
  const stops = () => root.querySelectorAll('button[data-kxed-range-date]').filter((cell) => cell.tabIndex === 0)
  expect(day('2026-02-04').disabled).toBe(true)
  expect(day('2026-02-05').disabled).toBe(false)
  expect(stops(), '没有选中时，第一个可用日格是唯一的停靠点').toStrictEqual([day('2026-02-05')])

  // 第一次点 2026-02-12 设为起点，第二次点更早的 2026-02-08 自动排序为 08..12。
  fire(day('2026-02-12'), 'click')
  expect(start.value).toBe('2026-02-12')
  expect(end.value).toBe('')
  expect(carrier.value).toBe('2026-02-12/')

  fire(day('2026-02-08'), 'click')
  expect(start.value).toBe('2026-02-08')
  expect(end.value).toBe('2026-02-12')
  expect(carrier.value).toBe('2026-02-08/2026-02-12')
  expect(day('2026-02-08').dataset.kxedRangeEdge).toBe('start')
  expect(day('2026-02-10').dataset.kxedInRange).toBe('true')
  expect(day('2026-02-12').dataset.kxedRangeEdge).toBe('end')
  expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])
  expect([startText.textContent, endText.textContent]).toStrictEqual(['2026-02-08', '2026-02-12'])
  expect(stops(), '选中的起点是唯一的停靠点').toStrictEqual([day('2026-02-08')])

  // 翻到下月，2026-03-21 超过 max 被禁用。
  fire(next, 'click')
  expect(title.textContent).toBe('Mar 2026')
  expect(day('2026-03-20').disabled).toBe(false)
  expect(day('2026-03-21').disabled).toBe(true)
})

it('恢复出的两端值、单端禁用与静态清除键保持同步', () => {
  const { root, start, end, startText, carrier, clear, fire } = mountRange({ month: '2026-02' })
  start.value = '2026-02-03'
  fire(start, 'input')
  end.value = '2026-02-07'
  fire(end, 'change')
  expect(carrier.value).toBe('2026-02-03/2026-02-07')

  start.disabled = true
  const d10 = defined(root.querySelector('button[data-kxed-range-date="2026-02-10"]'), '2026-02-10')
  fire(d10, 'click')
  expect(start.value).toBe('2026-02-03')
  expect(end.value).toBe('2026-02-10')

  start.disabled = false
  fire(clear, 'click')
  expect(start.value).toBe('')
  expect(end.value).toBe('')
  expect(carrier.value).toBe('')
  expect(startText.textContent).toBe('Start')
  expect(startText.classList.contains('kxed-date-input-placeholder')).toBe(true)
})

it('离线时点击预设按钮写入起止输入、派发 input 与 change 并同步载体', () => {
  const { root, start, end, carrier, fire } = mountRange({ month: '2026-02' })
  const today = new MiniElement('button', {
    kxedRangePreset: 'today',
    kxedRangeValue: '2026-04-15/2026-04-15',
    start: '2026-04-15',
    end: '2026-04-15',
  })
  const last7 = new MiniElement('button', {
    kxedRangePreset: 'last_7_days',
    start: '2026-04-09',
    end: '2026-04-15',
  })
  const disabledPreset = new MiniElement('button', {
    kxedRangePreset: 'last_month',
    start: '2026-03-01',
    end: '2026-03-31',
  })
  disabledPreset.disabled = true
  root.append(today, last7, disabledPreset)

  fire(last7, 'click')
  expect(start.value).toBe('2026-04-09')
  expect(end.value).toBe('2026-04-15')
  expect(carrier.value).toBe('2026-04-09/2026-04-15')
  expect(start.events.slice(-2)).toStrictEqual(['input', 'change'])
  expect(end.events.slice(-2)).toStrictEqual(['input', 'change'])
  expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])
  expect(last7.getAttribute('aria-pressed')).toBe('true')
  expect(today.getAttribute('aria-pressed')).toBe('false')

  fire(disabledPreset, 'click')
  expect(start.value).toBe('2026-04-09')
  expect(end.value).toBe('2026-04-15')
})

it('选取中悬停会预览范围，两端都有效时自动收起选择器', () => {
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    const { root, start, end, carrier, fire } = mountRange({ month: '2026-02' })
    const day = (iso: string) => defined(root.querySelector(`button[data-kxed-range-date="${iso}"]`), iso)

    // First click enters picking phase and keeps popover open
    fire(day('2026-02-10'), 'click')
    expect(root.dataset.kxedRangePhase).toBe('picking')
    expect(scope.open).toBe(true)

    // Hovering a later date previews the candidate range
    fire(day('2026-02-14'), 'pointerover')
    expect(day('2026-02-10').dataset.kxedRangeEdge).toBe('start')
    expect(day('2026-02-12').dataset.kxedInRange).toBe('true')
    expect(day('2026-02-14').dataset.kxedRangeEdge).toBe('end')

    // Hovering an earlier date reverses the preview cleanly
    fire(day('2026-02-07'), 'pointerover')
    expect(day('2026-02-07').dataset.kxedRangeEdge).toBe('start')
    expect(day('2026-02-08').dataset.kxedInRange).toBe('true')
    expect(day('2026-02-10').dataset.kxedRangeEdge).toBe('end')
    expect(day('2026-02-12').dataset.kxedInRange).toBe(undefined)

    // Leaving calendar body clears temporary preview back to anchor
    fire(day('2026-02-07'), 'pointerout', { relatedTarget: root })
    expect(day('2026-02-10').dataset.kxedRangeEdge).toBe('start')
    expect(day('2026-02-08').dataset.kxedInRange).toBe(undefined)

    // Selecting second date with no error closes the popover
    fire(day('2026-02-15'), 'click')
    expect(start.value).toBe('2026-02-10')
    expect(end.value).toBe('2026-02-15')
    expect(scope.open).toBe(false)

    // When carrier is marked aria-invalid, completing range does NOT auto-close
    scope.open = true
    carrier.setAttribute('aria-invalid', 'true')
    fire(day('2026-02-11'), 'click')
    fire(day('2026-02-13'), 'click')
    expect(scope.open).toBe(true)
  } finally {
    vi.unstubAllGlobals()
  }
})

it('双键模式没有隐藏载体时直接更新起止输入', () => {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag: string) => new MiniElement(tag) })
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    let handler: KxedDirectiveHandler = () => {}
    dateRangePlugin.setup(
      fake<KxedBrowser>({
        directive(name: string, _events: string[], callback: KxedDirectiveHandler) {
          if (name === 'date-range') handler = callback
          return () => {}
        },
      }),
    )
    const root = new MiniElement('div', {
      livecellDateRange: '',
      kxedRangeMode: 'dual',
      kxedRangeMonth: '2026-04',
      kxedRangeMonths: JSON.stringify(['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']),
      kxedFirstDay: '1',
    })
    const start = new MiniElement('input', { kxedRangePart: 'start' })
    const end = new MiniElement('input', { kxedRangePart: 'end' })
    const prev = new MiniElement('button', { kxedRangeNav: '-1' })
    const next = new MiniElement('button', { kxedRangeNav: '1' })
    const body = new MiniElement('tbody', { kxedRangeBody: '' })
    const clear = new MiniElement('button', { kxedRangeClear: '' })
    const last7 = new MiniElement('button', {
      kxedRangePreset: 'last_7_days',
      start: '2026-04-09',
      end: '2026-04-15',
    })
    const grid = new MiniElement('table')
    grid.className = 'kxed-calendar-grid'
    grid.append(body)
    root.append(start, end, prev, next, grid, clear, last7)

    const fire = (target: MiniElement, type: string) => handler(fake<HTMLElement>(root), fake<Event>({ type, target }), '')
    fire(next, 'click')
    fire(prev, 'click')
    fire(last7, 'click')
    expect(start.value).toBe('2026-04-09')
    expect(end.value).toBe('2026-04-15')
    expect(start.events.slice(-2)).toStrictEqual(['input', 'change'])
    expect(end.events.slice(-2)).toStrictEqual(['input', 'change'])
    expect(scope.open).toBe(false)

    fire(clear, 'click')
    expect(start.value).toBe('')
    expect(end.value).toBe('')
    expect(start.events.slice(-2)).toStrictEqual(['input', 'change'])
    expect(end.events.slice(-2)).toStrictEqual(['input', 'change'])
  } finally {
    vi.unstubAllGlobals()
  }
})

it('双键 live-change 模式在范围选完、点预设与清除时把两端合成一个批次提交', () => {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag: string) => new MiniElement(tag) })
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    let handler: KxedDirectiveHandler = () => {}
    const batches: unknown[] = []
    dateRangePlugin.setup(
      fake<KxedBrowser>({
        request: {
          batch(payload: unknown) {
            batches.push(payload)
            return Promise.resolve({})
          },
        },
        directive(name: string, _events: string[], callback: KxedDirectiveHandler) {
          if (name === 'date-range') handler = callback
          return () => {}
        },
      }),
    )
    const root = new MiniElement('div', {
      livecellDateRange: '',
      kxedRangeMode: 'dual',
      kxedRangeMonth: '2026-12',
      kxedRangeMonths: JSON.stringify(['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']),
      kxedFirstDay: '1',
    })
    const start = new MiniElement('input', {
      kxedRangePart: 'start',
      livecellModel: 'field:$table.audit_logs.f_created_at_from',
      livecellEvents: 'change',
    })
    const end = new MiniElement('input', {
      kxedRangePart: 'end',
      livecellModel: 'field:$table.audit_logs.f_created_at_to',
      livecellEvents: 'change',
    })
    const body = new MiniElement('tbody', { kxedRangeBody: '' })
    const day12 = new MiniElement('button', { kxedRangeDate: '2026-12-12' })
    const day14 = new MiniElement('button', { kxedRangeDate: '2026-12-14' })
    body.append(day12, day14)
    const grid = new MiniElement('table')
    grid.className = 'kxed-calendar-grid'
    grid.append(body)
    const clear = new MiniElement('button', { kxedRangeClear: '' })
    const last7 = new MiniElement('button', {
      kxedRangePreset: 'last_7_days',
      start: '2026-12-09',
      end: '2026-12-15',
    })
    root.append(start, end, grid, clear, last7)

    const fire = (target: MiniElement, type: string) => handler(fake<HTMLElement>(root), fake<Event>({ type, target }), '')

    const values = [1, 12, 14, 31].map((day) => `2026-12-${String(day).padStart(2, '0')}`)
    for (const first of values) {
      for (const second of values) {
        const count = batches.length
        day12.dataset.kxedRangeDate = first
        day14.dataset.kxedRangeDate = second
        scope.open = true
        fire(day12, 'click')
        expect(root.dataset.kxedRangePhase).toBe('picking')
        expect(scope.open).toBe(true)
        expect(start.value).toBe(first)
        expect(end.value).toBe('')
        expect(batches.length).toBe(count)
        expect(start.events.includes('change')).toBe(false)
        fire(day14, 'click')
        const [from, to] = [first, second].sort()
        expect(root.dataset.kxedRangePhase).toBe(undefined)
        expect(scope.open).toBe(false)
        expect([start.value, end.value]).toStrictEqual([from, to])
        expect(batches.length).toBe(count + 1)
        expect(batches.at(-1)).toStrictEqual({
          updates: [
            { path: start.dataset.livecellModel, value: from },
            { path: end.dataset.livecellModel, value: to },
          ],
          calls: [],
        })
        expect(start.events.includes('change')).toBe(false)
        expect(end.events.includes('change')).toBe(false)
      }
    }
    day12.dataset.kxedRangeDate = '2026-12-12'
    day14.dataset.kxedRangeDate = '2026-12-14'

    // 快捷预设：单次 batch 同时提交起止两端。
    scope.open = true
    fire(last7, 'click')
    expect(scope.open).toBe(false)
    expect(batches.at(-1)).toStrictEqual({
      updates: [
        { path: 'field:$table.audit_logs.f_created_at_from', value: '2026-12-09' },
        { path: 'field:$table.audit_logs.f_created_at_to', value: '2026-12-15' },
      ],
      calls: [],
    })

    // 行内清除：单次 batch 同时清空起止两端。
    fire(clear, 'click')
    expect(start.value).toBe('')
    expect(end.value).toBe('')
    expect(batches.at(-1)).toStrictEqual({
      updates: [
        { path: 'field:$table.audit_logs.f_created_at_from', value: '' },
        { path: 'field:$table.audit_logs.f_created_at_to', value: '' },
      ],
      calls: [],
    })

    // QueryFilter 草稿模式（无 livecellEvents="change"）同样在 picking 期间不提交、完成后单次 batch 写入双端草稿。
    delete start.dataset.livecellEvents
    delete end.dataset.livecellEvents
    start.dataset.livecellModel = 'field:$table.orders.draft_placed_at_from'
    end.dataset.livecellModel = 'field:$table.orders.draft_placed_at_to'
    const beforeDraftCount = batches.length
    scope.open = true
    fire(day12, 'click')
    expect(root.dataset.kxedRangePhase).toBe('picking')
    expect(batches.length).toBe(beforeDraftCount)
    expect(start.events.includes('input')).toBe(false)
    fire(day14, 'click')
    expect(scope.open).toBe(false)
    expect(batches.at(-1)).toStrictEqual({
      updates: [
        { path: 'field:$table.orders.draft_placed_at_from', value: '2026-12-12' },
        { path: 'field:$table.orders.draft_placed_at_to', value: '2026-12-14' },
      ],
      calls: [],
    })
  } finally {
    vi.unstubAllGlobals()
  }
})
