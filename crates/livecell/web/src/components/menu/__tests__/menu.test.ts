import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { menuItems, menuPlugin, typeaheadIndex } from '../menu-keys'

// 最近一次被 focus() 的替身。
let focused: FakeElement | null = null

class FakeElement {
  tagName: string
  attributes: Record<string, string>
  textContent: string
  children: FakeElement[] = []
  parent: FakeElement | null = null
  disabled = false
  clicked = 0

  constructor(tagName: string, attributes: Record<string, string> = {}, text = '') {
    this.tagName = tagName
    this.attributes = attributes
    this.textContent = text
  }
  append(child: FakeElement) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  matches(selector: string) {
    const [, name, prefix, value] = selector.match(/^\[([\w-]+)(?:(\^?)="([^"]*)")?\]$/) ?? []
    if (!name) return false
    if (value === undefined) return name in this.attributes
    return prefix ? String(this.attributes[name] ?? '').startsWith(value) : this.attributes[name] === value
  }
  closest(selector: string) {
    for (let element: FakeElement | null = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  focus() {
    focused = this
  }
  click() {
    this.clicked += 1
  }
}

function item(parent: FakeElement, label: string, tagName = 'BUTTON') {
  const row = parent.append(new FakeElement('DIV', { role: 'none' }))
  return row.append(new FakeElement(tagName, { role: 'menuitem' }, label))
}

function mountMenu() {
  vi.stubGlobal('Element', FakeElement)
  let handler: KxedDirectiveHandler = () => {}
  menuPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        expect(name).toBe('menu')
        expect(events).toStrictEqual(['keydown'])
        handler = callback
        return () => {}
      },
    }),
  )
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
  const fire = (target: FakeElement, key: string, extra: { defaultPrevented?: boolean; ctrlKey?: boolean } = {}) => {
    const event = { type: 'keydown', target, key, defaultPrevented: false, preventDefault: vi.fn<() => void>(), ...extra }
    handler(fake<HTMLElement>(root), fake<KeyboardEvent>(event), '')
    return event
  }
  return { fire, trigger, panel, edit, duplicate, move, nested, inbox, open }
}

it('菜单项只属于自己所在的层级，禁用项被跳过', () => {
  const { panel, edit, duplicate, move, nested, inbox, open } = mountMenu()
  expect(menuItems(fake<Element>(panel))).toStrictEqual([edit, duplicate, move, open])
  expect(menuItems(fake<Element>(nested))).toStrictEqual([inbox])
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
  expect(focused).toBe(duplicate)
  fire(duplicate, 'ArrowDown')
  expect(focused).toBe(move)
  fire(open, 'ArrowDown')
  expect(focused).toBe(edit)
  fire(edit, 'ArrowUp')
  expect(focused).toBe(open)
  fire(move, 'Home')
  expect(focused).toBe(edit)
  fire(edit, 'End')
  expect(focused).toBe(open)
})

it('子菜单项只在子菜单内移动焦点', () => {
  const { fire, inbox } = mountMenu()
  focused = null
  fire(inbox, 'ArrowDown')
  expect(focused).toBe(inbox)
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
  focused = null
  expect(fire(trigger, 'ArrowDown').preventDefault.mock.calls.length).toBe(0)
  expect(fire(edit, 'ArrowDown', { defaultPrevented: true }).preventDefault.mock.calls.length).toBe(0)
  expect(fire(edit, 'd', { ctrlKey: true }).preventDefault.mock.calls.length).toBe(0)
  expect(focused).toBe(null)
  const typed = fire(edit, 'd')
  expect(typed.preventDefault.mock.calls.length).toBe(1)
  expect(defined<FakeElement | null>(focused, '焦点').textContent).toBe('Duplicate')
})
