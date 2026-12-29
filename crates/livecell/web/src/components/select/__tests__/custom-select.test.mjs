import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { picker } from '../picker'
import { customSelectPlugin } from '../custom-select'
import { selectKeysPlugin } from '../select-keys'

class FakeElement {
  constructor(tag, { attributes = {}, dataset = {}, classes = [], text = '' } = {}) {
    this.tag = tag
    this.attributes = { ...attributes }
    this.dataset = { ...dataset }
    this.classes = new Set(classes)
    this.classList = { contains: (name) => this.classes.has(name) }
    this.textContent = text
    this.value = attributes.value ?? ''
    this.disabled = 'disabled' in attributes
    this.children = []
    this.parent = null
    this.events = []
    this.focused = false
    this.scrolled = false
    this.rect = { left: 0, right: 120, width: 120 }
  }
  append(child) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value)
    if (name === 'disabled') this.disabled = true
  }
  removeAttribute(name) {
    delete this.attributes[name]
    if (name === 'disabled') this.disabled = false
  }
  hasAttribute(name) {
    return name in this.attributes
  }
  matches(selector) {
    return selector.split(',').some((part) => this.matchesSingle(part.trim()))
  }
  matchesSingle(selector) {
    let rest = selector
    if (rest.endsWith(':not(:disabled)')) {
      if (this.disabled) return false
      rest = rest.slice(0, -':not(:disabled)'.length)
    }
    const tagMatch = rest.match(/^[a-z]+/)
    if (tagMatch) {
      if (this.tag !== tagMatch[0]) return false
      rest = rest.slice(tagMatch[0].length)
    }
    const tokens = rest.match(/(\.[\w-]+|\[[\w-]+(?:="[^"]*")?\])/g) || []
    if (tokens.join('') !== rest) return false
    return tokens.every((token) => {
      if (token.startsWith('.')) return this.classes.has(token.slice(1))
      const [, name, value] = token.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/) || []
      return value === undefined ? name in this.attributes : this.attributes[name] === value
    })
  }
  closest(selector) {
    for (let node = this; node; node = node.parent) if (node.matches(selector)) return node
    return null
  }
  contains(node) {
    for (let current = node; current; current = current.parent) if (current === this) return true
    return false
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((node) => node.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  dispatchEvent(event) {
    this.events.push({ type: event.type, bubbles: event.bubbles })
    return true
  }
  focus() {
    this.focused = true
    if (globalThis.document) globalThis.document.activeElement = this
  }
  scrollIntoView() {
    this.scrolled = true
  }
  getClientRects() {
    return [this.rect]
  }
  getBoundingClientRect() {
    return this.rect
  }
}

function buildSelect({ selected = '10', disabledInput = false } = {}) {
  const root = new FakeElement('div', {
    classes: ['kxed-select-panel', 'kxed-picker-root'],
    attributes: { 'data-livecell-custom-select': '' },
  })
  const inputAttrs = { type: 'hidden', 'data-kxed-select-input': '', value: selected }
  if (disabledInput) inputAttrs.disabled = ''
  const input = root.append(new FakeElement('input', { attributes: inputAttrs }))
  const trigger = root.append(new FakeElement('button', { classes: ['kxed-input', 'kxed-select-trigger'], attributes: { role: 'combobox' } }))
  const label = trigger.append(new FakeElement('span', { classes: ['kxed-select-trigger-text'], attributes: { 'data-kxed-select-label': '' }, text: `${selected} / page` }))
  const dropdown = root.append(new FakeElement('div', { classes: ['kxed-select-dropdown'] }))
  const list = dropdown.append(new FakeElement('div', { classes: ['kxed-select-list'], attributes: { role: 'listbox' } }))
  const makeOption = (value, text, extra = {}) =>
    list.append(
      new FakeElement('button', {
        classes: ['kxed-select-option'],
        attributes: { role: 'option', 'aria-selected': String(value === selected), ...extra },
        dataset: { kxedValue: value, kxedLabel: text },
        text,
      }),
    )
  const opt10 = makeOption('10', '10 / page')
  const opt20 = makeOption('20', '20 / page')
  const opt50 = makeOption('50', '50 / page', { disabled: '' })
  const opt100 = makeOption('100', '100 / page')
  return { root, input, trigger, label, dropdown, options: [opt10, opt20, opt50, opt100] }
}

function setupPlugin(scope) {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('window', { Alpine: { $data: () => scope } })
  let handler
  const dispose = customSelectPlugin.setup({
    directive(name, events, callback) {
      assert.equal(name, 'custom-select')
      assert.deepEqual(events, ['click'])
      handler = callback
      return () => {}
    },
  })
  return { click: (root, target) => handler(root, { target, defaultPrevented: false }, ''), dispose }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

test('customSelectPlugin syncs hidden input, label, aria-selected, closes picker and bubbles input/change', () => {
  const { root, input, label, options } = buildSelect({ selected: '10' })
  const inner = options[1].append(new FakeElement('span', { text: '20 / page' }))
  const scope = { open: true }
  const { click, dispose } = setupPlugin(scope)

  click(root, inner)
  assert.equal(input.value, '20')
  assert.equal(label.textContent, '20 / page')
  assert.equal(options[0].getAttribute('aria-selected'), 'false')
  assert.equal(options[1].getAttribute('aria-selected'), 'true')
  assert.equal(scope.open, false)
  assert.deepEqual(input.events, [
    { type: 'input', bubbles: true },
    { type: 'change', bubbles: true },
  ])
  dispose()
})

test('customSelectPlugin ignores disabled options and disabled hidden inputs', () => {
  const { root, input, label, options } = buildSelect({ selected: '10' })
  const scope = { open: true }
  const { click } = setupPlugin(scope)

  click(root, options[2])
  assert.equal(input.value, '10')
  assert.equal(label.textContent, '10 / page')
  assert.equal(scope.open, true)
  assert.deepEqual(input.events, [])

  const locked = buildSelect({ selected: '10', disabledInput: true })
  click(locked.root, locked.options[1])
  assert.equal(locked.input.value, '10')
  assert.deepEqual(locked.input.events, [])
})

test('searchless kxedPicker focuses selected or first option, roams with arrow keys and restores focus on Escape', async () => {
  const { root, trigger, options } = buildSelect({ selected: '20' })
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal(
    'MutationObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  let keydownListener
  const doc = {
    activeElement: trigger,
    body: new FakeElement('body'),
    documentElement: { clientWidth: 1024 },
    addEventListener: (name, fn) => {
      if (name === 'keydown') keydownListener = fn
    },
    removeEventListener: () => {},
  }
  vi.stubGlobal('document', doc)

  const disposeKeys = selectKeysPlugin.setup({})
  const watchers = new Map()
  const component = Object.assign(picker(), {
    $el: root,
    $watch: (name, fn) => watchers.set(name, fn),
  })
  component.init()
  const setOpen = (next) => {
    component.open = next
    watchers.get('open')(next)
  }

  setOpen(true)
  await Promise.resolve()
  assert.equal(doc.activeElement, options[1], '打开时自动聚焦已选项')

  const press = (key) => {
    let prevented = false
    keydownListener({ key, target: doc.activeElement, defaultPrevented: false, altKey: false, ctrlKey: false, metaKey: false, preventDefault: () => (prevented = true) })
    return prevented
  }
  assert.equal(press('ArrowDown'), true)
  assert.equal(doc.activeElement, options[3], '方向键跳过禁用项 50 落到 100')
  assert.equal(press('Home'), true)
  assert.equal(doc.activeElement, options[0])
  assert.equal(press('End'), true)
  assert.equal(doc.activeElement, options[3])

  let stopped = false
  component.escape({ target: doc.activeElement, stopPropagation: () => (stopped = true), preventDefault: () => {} })
  watchers.get('open')(component.open)
  assert.equal(stopped, true)
  assert.equal(component.open, false)
  assert.equal(doc.activeElement, trigger, 'Escape 关闭后焦点归还触发器')

  // 无已选项时回退聚焦第一个可用选项。
  options[1].setAttribute('aria-selected', 'false')
  setOpen(true)
  await Promise.resolve()
  assert.equal(doc.activeElement, options[0])
  disposeKeys()
})
