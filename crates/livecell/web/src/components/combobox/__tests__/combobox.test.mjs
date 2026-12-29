import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { comboboxPlugin } from '../combobox'

function fakeNode(id, extra = {}) {
  const attributes = new Map()
  return Object.assign(extra.base || {}, {
    id,
    hidden: false,
    style: { display: '' },
    dataset: {},
    getAttribute: (name) => (attributes.has(name) ? attributes.get(name) : null),
    setAttribute: (name, value) => attributes.set(name, String(value)),
    removeAttribute: (name) => attributes.delete(name),
    hasAttribute: (name) => attributes.has(name),
    closest: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    ...extra.methods,
  })
}

test('combobox Enter picks only while x-show keeps the popup displayed', () => {
  class FakeInput {}
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLTextAreaElement', class {})
  const clicks = []
  const option = fakeNode('city-listbox-0', { methods: { click: () => clicks.push('city-listbox-0') } })
  const popup = fakeNode('city-listbox', {
    methods: {
      contains: (node) => node === option,
      querySelectorAll: (selector) => (selector === '[role="option"]' ? [option] : []),
    },
  })
  const control = fakeNode('city', { base: new FakeInput() })
  control.dataset.livecellCombobox = 'city-listbox'
  const nodes = { city: control, 'city-listbox': popup, 'city-listbox-0': option }
  vi.stubGlobal('document', { getElementById: (id) => nodes[id] || null })
  let keydown
  const dispose = comboboxPlugin.setup({
    directive: (_name, _events, callback) => ((keydown = callback), () => {}),
    hook: () => () => {},
  })
  const press = (key) => {
    let prevented = false
    keydown(control, { key, defaultPrevented: false, preventDefault: () => (prevented = true) })
    return prevented
  }

  assert.equal(press('ArrowDown'), true)
  assert.equal(control.getAttribute('aria-activedescendant'), 'city-listbox-0')
  popup.style.display = 'none'
  assert.equal(press('Enter'), false, 'x-show 收起的面板把 Enter 留给输入框')
  assert.deepEqual(clicks, [])
  popup.style.display = ''
  assert.equal(press('Enter'), true)
  assert.deepEqual(clicks, ['city-listbox-0'])
  dispose()
  vi.unstubAllGlobals()
})
