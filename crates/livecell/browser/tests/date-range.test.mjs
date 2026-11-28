import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { dateRangePlugin, earlierBound, joinRange, laterBound } from '../extensions/date-range.ts'

class FakeElement {
  constructor(tagName, attributes = {}, dataset = {}) {
    this.tagName = tagName
    this.attributes = { ...attributes }
    this.dataset = dataset
    this.children = []
    this.value = ''
    this.events = []
  }
  append(child) {
    this.children.push(child)
    return child
  }
  matches(selector) {
    const [, tag, name] = selector.match(/^(\w*)\[([\w-]+)\]$/) || []
    if (!name) return false
    return (!tag || tag.toUpperCase() === this.tagName) && name in this.attributes
  }
  querySelectorAll(selector) {
    return this.children.filter((element) => element.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  setAttribute(name, value) {
    this.attributes[name] = value
  }
  removeAttribute(name) {
    delete this.attributes[name]
  }
  dispatchEvent(event) {
    this.events.push(event.type)
    return true
  }
}

function mount(dataset = {}) {
  vi.stubGlobal('Element', FakeElement)
  const handlers = {}
  dateRangePlugin.setup({
    directive(name, events, callback) {
      handlers[name] = { events, callback }
      return () => {}
    },
  })
  const root = new FakeElement('DIV', { 'data-livecell-date-range': '' }, dataset)
  const start = root.append(new FakeElement('INPUT', { 'data-kxed-range-part': 'start' }, { kxedRangePart: 'start' }))
  const end = root.append(new FakeElement('INPUT', { 'data-kxed-range-part': 'end' }, { kxedRangePart: 'end' }))
  const carrier = root.append(new FakeElement('INPUT', { 'data-kxed-carrier': '' }))
  const fire = (target, type) => handlers['date-range'].callback(root, { type, target }, '')
  return { handlers, root, start, end, carrier, fire }
}

test('the plugin registers the date-range directive on input and change', () => {
  const { handlers } = mount()
  assert.equal(dateRangePlugin.name, 'kxed:date-range')
  assert.deepEqual(handlers['date-range'].events, ['input', 'change'])
})

test('joinRange writes the ISO 8601 interval and an empty string when both ends are blank', () => {
  assert.equal(joinRange('2026-01-01', '2026-01-31'), '2026-01-01/2026-01-31')
  assert.equal(joinRange('2026-01-01', ''), '2026-01-01/')
  assert.equal(joinRange('', '2026-01-31'), '/2026-01-31')
  assert.equal(joinRange(' ', ''), '')
})

test('bounds keep the tighter ISO date and treat a blank side as no bound', () => {
  assert.equal(laterBound('2026-02-01', '2026-01-15'), '2026-02-01')
  assert.equal(laterBound('', '2026-01-15'), '2026-01-15')
  assert.equal(earlierBound('2026-02-01', '2026-03-01'), '2026-02-01')
  assert.equal(earlierBound('2026-02-01', ''), '2026-02-01')
})

test('editing one end writes the carrier and narrows the other end', () => {
  const { start, end, carrier, fire } = mount({ kxedRangeMin: '2026-01-01', kxedRangeMax: '2026-12-31' })
  start.value = '2026-03-10'
  fire(start, 'input')
  assert.equal(carrier.value, '2026-03-10/')
  assert.deepEqual(carrier.events, ['input'])
  assert.equal(end.attributes.min, '2026-03-10')
  assert.equal(start.attributes.max, '2026-12-31')

  end.value = '2026-04-01'
  fire(end, 'input')
  assert.equal(carrier.value, '2026-03-10/2026-04-01')
  assert.equal(start.attributes.max, '2026-04-01')
})

test('change forwards a change event even when input already wrote the carrier', () => {
  const { start, carrier, fire } = mount()
  start.value = '2026-03-10'
  fire(start, 'input')
  fire(start, 'change')
  assert.deepEqual(carrier.events, ['input', 'change'])
})

test('clearing both ends empties the carrier and drops the local bounds', () => {
  const { start, end, carrier, fire } = mount()
  start.value = '2026-03-10'
  end.value = '2026-04-01'
  fire(end, 'input')
  start.value = ''
  end.value = ''
  fire(start, 'input')
  assert.equal(carrier.value, '')
  assert.equal('min' in end.attributes, false)
  assert.equal('max' in start.attributes, false)
})

test('events from outside the parts are ignored', () => {
  const { carrier, fire } = mount()
  fire(carrier, 'input')
  assert.deepEqual(carrier.events, [])
})
