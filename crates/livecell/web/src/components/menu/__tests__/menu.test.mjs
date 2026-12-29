import { expect, it, vi } from 'vite-plus/test'
import { menuItems, menuPlugin, typeaheadIndex } from '../menu-keys'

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
      expect(name).toBe('menu')
      expect(events).toStrictEqual(['keydown'])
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

it('菜单项只属于自己所在的层级，禁用项被跳过', () => {
  const { panel, edit, duplicate, move, nested, inbox, open } = mountMenu()
  expect(menuItems(panel)).toStrictEqual([edit, duplicate, move, open])
  expect(menuItems(nested)).toStrictEqual([inbox])
})

it('首字母查找从当前项之后开始，到末尾后绕回', () => {
  const labels = ['Edit', 'Duplicate', 'Delete', 'Open']
  expect(typeaheadIndex(labels, 1, 'd')).toBe(2)
  expect(typeaheadIndex(labels, 2, 'D')).toBe(1)
  expect(typeaheadIndex(labels, -1, 'o')).toBe(3)
  expect(typeaheadIndex(labels, 0, 'x')).toBe(-1)
})

it('方向键、Home 与 End 在同一层内移动焦点并首尾循环', () => {
  const { fire, edit, duplicate, move, open } = mountMenu()
  const down = fire(edit, 'ArrowDown')
  expect(down.preventDefault.mock.calls.length).toBe(1)
  expect(globalThis.focused).toBe(duplicate)
  fire(duplicate, 'ArrowDown')
  expect(globalThis.focused).toBe(move)
  fire(open, 'ArrowDown')
  expect(globalThis.focused).toBe(edit)
  fire(edit, 'ArrowUp')
  expect(globalThis.focused).toBe(open)
  fire(move, 'Home')
  expect(globalThis.focused).toBe(edit)
  fire(edit, 'End')
  expect(globalThis.focused).toBe(open)
})

it('子菜单项只在子菜单内移动焦点', () => {
  const { fire, inbox } = mountMenu()
  globalThis.focused = null
  fire(inbox, 'ArrowDown')
  expect(globalThis.focused).toBe(inbox)
})

it('空格键激活链接项，按钮项保留原生激活', () => {
  const { fire, edit, open } = mountMenu()
  const onLink = fire(open, ' ')
  expect(onLink.preventDefault.mock.calls.length).toBe(1)
  expect(open.clicked).toBe(1)
  const onButton = fire(edit, ' ')
  expect(onButton.preventDefault.mock.calls.length).toBe(0)
  expect(edit.clicked).toBe(0)
})

it('菜单项之外的按键、已处理的按键与带修饰键的按键不处理', () => {
  const { fire, trigger, edit } = mountMenu()
  globalThis.focused = null
  expect(fire(trigger, 'ArrowDown').preventDefault.mock.calls.length).toBe(0)
  expect(fire(edit, 'ArrowDown', { defaultPrevented: true }).preventDefault.mock.calls.length).toBe(0)
  expect(fire(edit, 'd', { ctrlKey: true }).preventDefault.mock.calls.length).toBe(0)
  expect(globalThis.focused).toBe(null)
  const typed = fire(edit, 'd')
  expect(typed.preventDefault.mock.calls.length).toBe(1)
  expect(globalThis.focused.textContent).toBe('Duplicate')
})
