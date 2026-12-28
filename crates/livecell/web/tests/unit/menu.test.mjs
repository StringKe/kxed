import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { menuItems, menuPlugin, typeaheadIndex } from '../../src/extensions/menu.ts'

class FakeElement {
  constructor(tagName, attributes = {}, text = '') {
    this.tagName = tagName
    this.attributes = attributes
    this.textContent = text
    this.children = []
    this.parent = null
    this.disabled = false
    this.clicked = 0
  }
  append(child) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  matches(selector) {
    const [, name, prefix, value] = selector.match(/^\[([\w-]+)(?:(\^?)="([^"]*)")?\]$/) || []
    if (!name) return false
    if (value === undefined) return name in this.attributes
    return prefix ? String(this.attributes[name] ?? '').startsWith(value) : this.attributes[name] === value
  }
  closest(selector) {
    for (let element = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  focus() {
    globalThis.focused = this
  }
  click() {
    this.clicked += 1
  }
}

function item(parent, label, tagName = 'BUTTON') {
  const row = parent.append(new FakeElement('DIV', { role: 'none' }))
  return row.append(new FakeElement(tagName, { role: 'menuitem' }, label))
}

function mountMenu() {
  vi.stubGlobal('Element', FakeElement)
  let handler
  menuPlugin.setup({
    directive(name, events, callback) {
      assert.equal(name, 'menu')
      assert.deepEqual(events, ['keydown'])
      handler = callback
      return () => {}
    },
  })
  const root = new FakeElement('DIV', { 'data-livecell-menu': '' })
  const trigger = root.append(new FakeElement('BUTTON', { 'aria-haspopup': 'menu' }, 'More'))
  const panel = root.append(new FakeElement('DIV', { role: 'menu' }))
  const edit = item(panel, 'Edit')
  const locked = item(panel, 'Lock')
  locked.disabled = true
  const group = panel.append(new FakeElement('DIV', { role: 'group' }))
  const duplicate = item(group, 'Duplicate')
  const sub = panel.append(new FakeElement('DIV', { role: 'none' }))
  const move = sub.append(new FakeElement('BUTTON', { role: 'menuitem', 'aria-haspopup': 'menu' }, 'Move to'))
  const nested = sub.append(new FakeElement('DIV', { role: 'menu' }))
  const inbox = item(nested, 'Inbox')
  const open = item(panel, 'Open invoice', 'A')
  const fire = (target, key, extra = {}) => {
    const event = { type: 'keydown', target, key, defaultPrevented: false, preventDefault: vi.fn(), ...extra }
    handler(root, event, '')
    return event
  }
  return { fire, trigger, panel, edit, duplicate, move, nested, inbox, open }
}

test('items belong to their own menu level and disabled items are skipped', () => {
  const { panel, edit, duplicate, move, nested, inbox, open } = mountMenu()
  assert.deepEqual(menuItems(panel), [edit, duplicate, move, open])
  assert.deepEqual(menuItems(nested), [inbox])
})

test('typeahead searches after the current item and wraps around', () => {
  const labels = ['Edit', 'Duplicate', 'Delete', 'Open']
  assert.equal(typeaheadIndex(labels, 1, 'd'), 2)
  assert.equal(typeaheadIndex(labels, 2, 'D'), 1)
  assert.equal(typeaheadIndex(labels, -1, 'o'), 3)
  assert.equal(typeaheadIndex(labels, 0, 'x'), -1)
})

test('arrow keys, home and end rove through one level and wrap', () => {
  const { fire, edit, duplicate, move, open } = mountMenu()
  const down = fire(edit, 'ArrowDown')
  assert.equal(down.preventDefault.mock.calls.length, 1)
  assert.equal(globalThis.focused, duplicate)
  fire(duplicate, 'ArrowDown')
  assert.equal(globalThis.focused, move)
  fire(open, 'ArrowDown')
  assert.equal(globalThis.focused, edit)
  fire(edit, 'ArrowUp')
  assert.equal(globalThis.focused, open)
  fire(move, 'Home')
  assert.equal(globalThis.focused, edit)
  fire(edit, 'End')
  assert.equal(globalThis.focused, open)
})

test('submenu items rove inside the submenu only', () => {
  const { fire, inbox } = mountMenu()
  globalThis.focused = null
  fire(inbox, 'ArrowDown')
  assert.equal(globalThis.focused, inbox)
})

test('space activates links while buttons keep their native activation', () => {
  const { fire, edit, open } = mountMenu()
  const onLink = fire(open, ' ')
  assert.equal(onLink.preventDefault.mock.calls.length, 1)
  assert.equal(open.clicked, 1)
  const onButton = fire(edit, ' ')
  assert.equal(onButton.preventDefault.mock.calls.length, 0)
  assert.equal(edit.clicked, 0)
})

test('keys outside menu items, handled keys and modified keys are left alone', () => {
  const { fire, trigger, edit } = mountMenu()
  globalThis.focused = null
  assert.equal(fire(trigger, 'ArrowDown').preventDefault.mock.calls.length, 0)
  assert.equal(fire(edit, 'ArrowDown', { defaultPrevented: true }).preventDefault.mock.calls.length, 0)
  assert.equal(fire(edit, 'd', { ctrlKey: true }).preventDefault.mock.calls.length, 0)
  assert.equal(globalThis.focused, null)
  const typed = fire(edit, 'd')
  assert.equal(typed.preventDefault.mock.calls.length, 1)
  assert.equal(globalThis.focused.textContent, 'Duplicate')
})
