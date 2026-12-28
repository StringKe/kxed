import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { dateRangePlugin, earlierBound, joinRange, laterBound, pickRangeDate } from '../../src/extensions/date-range.ts'
import { monthDays, shiftYearMonth } from '../../src/extensions/date-range-calendar.ts'

class MiniElement {
  constructor(tagName, dataset = {}) {
    this.tagName = tagName.toUpperCase()
    this.dataset = { ...dataset }
    this.attributes = {}
    this.className = ''
    this.children = []
    this.parentElement = null
    this.value = ''
    this.disabled = false
    this.readOnly = false
    this.text = ''
    this.events = []
    const classes = new Set()
    this.classList = {
      contains: (name) => classes.has(name),
      toggle: (name, on) => (on ? classes.add(name) : classes.delete(name)),
    }
  }
  get textContent() {
    return this.text
  }
  // 与 DOM 一致：写 textContent 换掉全部子节点，翻月重铺日格时旧格随之移除。
  set textContent(value) {
    this.text = String(value)
    this.children = []
  }
  append(...nodes) {
    for (const node of nodes) {
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value)
    if (name.startsWith('data-')) {
      const key = name.slice(5).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())
      this.dataset[key] = String(value)
    }
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  matches(selector) {
    if (selector === '.kxed-calendar-grid') return this.className.split(/\s+/).includes('kxed-calendar-grid')
    const match = selector.match(/^(\w*)\[([\w-]+)(?:="([^"]*)")?\]$/)
    if (!match) return false
    const [, tag, attr, expected] = match
    if (tag && tag.toUpperCase() !== this.tagName) return false
    const key = attr.startsWith('data-') ? attr.slice(5).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase()) : null
    const val = key ? this.dataset[key] : this.attributes[attr]
    if (val === undefined) return false
    return expected === undefined || val === expected
  }
  closest(selector) {
    let cur = this
    while (cur) {
      if (cur.matches(selector)) return cur
      cur = cur.parentElement
    }
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((el) => el.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  dispatchEvent(event) {
    this.events.push(event.type)
    return true
  }
}

function mountRange(options = {}) {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag) => new MiniElement(tag) })
  let handler = null
  let registeredEvents = []
  dateRangePlugin.setup({
    directive(name, events, callback) {
      if (name === 'date-range') {
        registeredEvents = events
        handler = callback
      }
      return () => {}
    },
  })
  const root = new MiniElement('div', {
    livecellDateRange: '',
    kxedRangeMonth: options.month || '2026-02',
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
  const fire = (target, type, extra = {}) => handler(root, { type, target, ...extra }, '')
  // 借一次翻月再翻回铺出当月日格按钮。
  fire(next, 'click')
  fire(prev, 'click')
  return { root, start, end, startText, endText, carrier, prev, next, title, body, clear, registeredEvents, fire }
}

test('pure helpers shift months, build grid and sort two-click range picks', () => {
  assert.equal(joinRange('2026-02-05', '2026-02-10'), '2026-02-05/2026-02-10')
  assert.equal(joinRange('', ''), '')
  assert.equal(earlierBound('2026-02-05', '2026-02-10'), '2026-02-05')
  assert.equal(laterBound('2026-02-05', '2026-02-10'), '2026-02-10')
  assert.equal(shiftYearMonth('2026-12', 1).key, '2027-01')
  assert.equal(shiftYearMonth('2026-01', -1).key, '2025-12')
  const feb = monthDays(2026, 2, 1)
  assert.equal(feb.filter((iso) => iso.startsWith('2026-02')).length, 28)
  assert.equal(feb[0], '2026-01-26', 'weeks are completed with adjacent month days')
  assert.equal(feb.length % 7, 0)

  const first = pickRangeDate({ start: '', end: '', picking: false, disableStart: false, disableEnd: false }, '2026-02-15')
  assert.deepEqual(first, { start: '2026-02-15', end: '', picking: true })
  const reversed = pickRangeDate({ ...first, disableStart: false, disableEnd: false }, '2026-02-05')
  assert.deepEqual(reversed, { start: '2026-02-05', end: '2026-02-15', picking: false })
})

test('clicking range calendar navigates months, selects sorted ranges and highlights days', () => {
  const { root, start, end, startText, endText, carrier, next, title, registeredEvents, fire } = mountRange({
    month: '2026-02',
    min: '2026-02-05',
    max: '2026-03-20',
  })
  assert.deepEqual(registeredEvents, ['input', 'change', 'click', 'pointerover', 'pointerout'])
  assert.equal(title.textContent, 'Feb 2026')
  const day = (iso) => root.querySelector(`button[data-kxed-range-date="${iso}"]`)
  const stops = () => root.querySelectorAll('button[data-kxed-range-date]').filter((cell) => cell.tabIndex === 0)
  assert.equal(day('2026-02-04').disabled, true)
  assert.equal(day('2026-02-05').disabled, false)
  assert.deepEqual(stops(), [day('2026-02-05')], 'nothing selected: the first enabled day is the only tab stop')

  // 第一次点 2026-02-12 设为起点，第二次点更早的 2026-02-08 自动排序为 08..12。
  fire(day('2026-02-12'), 'click')
  assert.equal(start.value, '2026-02-12')
  assert.equal(end.value, '')
  assert.equal(carrier.value, '2026-02-12/')

  fire(day('2026-02-08'), 'click')
  assert.equal(start.value, '2026-02-08')
  assert.equal(end.value, '2026-02-12')
  assert.equal(carrier.value, '2026-02-08/2026-02-12')
  assert.equal(day('2026-02-08').dataset.kxedRangeEdge, 'start')
  assert.equal(day('2026-02-10').dataset.kxedInRange, 'true')
  assert.equal(day('2026-02-12').dataset.kxedRangeEdge, 'end')
  assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])
  assert.deepEqual([startText.textContent, endText.textContent], ['2026-02-08', '2026-02-12'])
  assert.deepEqual(stops(), [day('2026-02-08')], 'the selected start is the only tab stop')

  // 翻到下月，2026-03-21 超过 max 被禁用。
  fire(next, 'click')
  assert.equal(title.textContent, 'Mar 2026')
  assert.equal(day('2026-03-20').disabled, false)
  assert.equal(day('2026-03-21').disabled, true)
})

test('restored part values, single-end disable and static clear button stay synchronized', () => {
  const { root, start, end, startText, carrier, clear, fire } = mountRange({ month: '2026-02' })
  start.value = '2026-02-03'
  fire(start, 'input')
  end.value = '2026-02-07'
  fire(end, 'change')
  assert.equal(carrier.value, '2026-02-03/2026-02-07')

  start.disabled = true
  const d10 = root.querySelector('button[data-kxed-range-date="2026-02-10"]')
  fire(d10, 'click')
  assert.equal(start.value, '2026-02-03')
  assert.equal(end.value, '2026-02-10')

  start.disabled = false
  fire(clear, 'click')
  assert.equal(start.value, '')
  assert.equal(end.value, '')
  assert.equal(carrier.value, '')
  assert.equal(startText.textContent, 'Start')
  assert.equal(startText.classList.contains('kxed-date-input-placeholder'), true)
})

test('clicking a preset button writes start/end inputs, dispatches input/change and syncs carrier offline', () => {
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
  assert.equal(start.value, '2026-04-09')
  assert.equal(end.value, '2026-04-15')
  assert.equal(carrier.value, '2026-04-09/2026-04-15')
  assert.deepEqual(start.events.slice(-2), ['input', 'change'])
  assert.deepEqual(end.events.slice(-2), ['input', 'change'])
  assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])
  assert.equal(last7.getAttribute('aria-pressed'), 'true')
  assert.equal(today.getAttribute('aria-pressed'), 'false')

  fire(disabledPreset, 'click')
  assert.equal(start.value, '2026-04-09')
  assert.equal(end.value, '2026-04-15')
})

test('picking state previews hovered range and auto-closes picker when both ends are valid', () => {
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    const { root, start, end, carrier, fire } = mountRange({ month: '2026-02' })
    const day = (iso) => root.querySelector(`button[data-kxed-range-date="${iso}"]`)

    // First click enters picking phase and keeps popover open
    fire(day('2026-02-10'), 'click')
    assert.equal(root.dataset.kxedRangePhase, 'picking')
    assert.equal(scope.open, true)

    // Hovering a later date previews the candidate range
    fire(day('2026-02-14'), 'pointerover')
    assert.equal(day('2026-02-10').dataset.kxedRangeEdge, 'start')
    assert.equal(day('2026-02-12').dataset.kxedInRange, 'true')
    assert.equal(day('2026-02-14').dataset.kxedRangeEdge, 'end')

    // Hovering an earlier date reverses the preview cleanly
    fire(day('2026-02-07'), 'pointerover')
    assert.equal(day('2026-02-07').dataset.kxedRangeEdge, 'start')
    assert.equal(day('2026-02-08').dataset.kxedInRange, 'true')
    assert.equal(day('2026-02-10').dataset.kxedRangeEdge, 'end')
    assert.equal(day('2026-02-12').dataset.kxedInRange, undefined)

    // Leaving calendar body clears temporary preview back to anchor
    fire(day('2026-02-07'), 'pointerout', { relatedTarget: root })
    assert.equal(day('2026-02-10').dataset.kxedRangeEdge, 'start')
    assert.equal(day('2026-02-08').dataset.kxedInRange, undefined)

    // Selecting second date with no error closes the popover
    fire(day('2026-02-15'), 'click')
    assert.equal(start.value, '2026-02-10')
    assert.equal(end.value, '2026-02-15')
    assert.equal(scope.open, false)

    // When carrier is marked aria-invalid, completing range does NOT auto-close
    scope.open = true
    carrier.setAttribute('aria-invalid', 'true')
    fire(day('2026-02-11'), 'click')
    fire(day('2026-02-13'), 'click')
    assert.equal(scope.open, true)
  } finally {
    vi.unstubAllGlobals()
  }
})

test('dual-key mode updates start/end inputs without a hidden carrier', () => {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag) => new MiniElement(tag) })
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    let handler = null
    dateRangePlugin.setup({
      directive(name, _events, callback) {
        if (name === 'date-range') handler = callback
        return () => {}
      },
    })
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

    const fire = (target, type) => handler(root, { type, target }, '')
    fire(next, 'click')
    fire(prev, 'click')
    fire(last7, 'click')
    assert.equal(start.value, '2026-04-09')
    assert.equal(end.value, '2026-04-15')
    assert.deepEqual(start.events.slice(-2), ['input', 'change'])
    assert.deepEqual(end.events.slice(-2), ['input', 'change'])
    assert.equal(scope.open, false)

    fire(clear, 'click')
    assert.equal(start.value, '')
    assert.equal(end.value, '')
    assert.deepEqual(start.events.slice(-2), ['input', 'change'])
    assert.deepEqual(end.events.slice(-2), ['input', 'change'])
  } finally {
    vi.unstubAllGlobals()
  }
})

test('dual-key live-change mode batches both ends atomically on range completion, preset, and clear', () => {
  vi.stubGlobal('Element', MiniElement)
  vi.stubGlobal('document', { createElement: (tag) => new MiniElement(tag) })
  const scope = { open: true }
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  try {
    let handler = null
    const batches = []
    dateRangePlugin.setup({
      request: {
        batch(payload) {
          batches.push(payload)
          return Promise.resolve({})
        },
      },
      directive(name, _events, callback) {
        if (name === 'date-range') handler = callback
        return () => {}
      },
    })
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

    const fire = (target, type) => handler(root, { type, target }, '')

    const values = [1, 12, 14, 31].map((day) => `2026-12-${String(day).padStart(2, '0')}`)
    for (const first of values) {
      for (const second of values) {
        const count = batches.length
        day12.dataset.kxedRangeDate = first
        day14.dataset.kxedRangeDate = second
        scope.open = true
        fire(day12, 'click')
        assert.equal(root.dataset.kxedRangePhase, 'picking')
        assert.equal(scope.open, true)
        assert.equal(start.value, first)
        assert.equal(end.value, '')
        assert.equal(batches.length, count)
        assert.equal(start.events.includes('change'), false)
        fire(day14, 'click')
        const [from, to] = [first, second].sort()
        assert.equal(root.dataset.kxedRangePhase, undefined)
        assert.equal(scope.open, false)
        assert.deepEqual([start.value, end.value], [from, to])
        assert.equal(batches.length, count + 1)
        assert.deepEqual(batches.at(-1), {
          updates: [
            { path: start.dataset.livecellModel, value: from },
            { path: end.dataset.livecellModel, value: to },
          ],
          calls: [],
        })
        assert.equal(start.events.includes('change'), false)
        assert.equal(end.events.includes('change'), false)
      }
    }
    day12.dataset.kxedRangeDate = '2026-12-12'
    day14.dataset.kxedRangeDate = '2026-12-14'

    // 快捷预设：单次 batch 同时提交起止两端。
    scope.open = true
    fire(last7, 'click')
    assert.equal(scope.open, false)
    assert.deepEqual(batches.at(-1), {
      updates: [
        { path: 'field:$table.audit_logs.f_created_at_from', value: '2026-12-09' },
        { path: 'field:$table.audit_logs.f_created_at_to', value: '2026-12-15' },
      ],
      calls: [],
    })

    // 行内清除：单次 batch 同时清空起止两端。
    fire(clear, 'click')
    assert.equal(start.value, '')
    assert.equal(end.value, '')
    assert.deepEqual(batches.at(-1), {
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
    assert.equal(root.dataset.kxedRangePhase, 'picking')
    assert.equal(batches.length, beforeDraftCount)
    assert.equal(start.events.includes('input'), false)
    fire(day14, 'click')
    assert.equal(scope.open, false)
    assert.deepEqual(batches.at(-1), {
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
