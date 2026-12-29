import { afterEach, expect, it, vi } from 'vite-plus/test'
import { matchesShortcut } from '#runtime/behavior/affordances'
import { Element, Input, setup } from './interaction-support'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('data-livecell-update 的 JSON 值：按钮在 click 时发送，表单控件在 change 时发送', () => {
  const harness = setup()
  const button = new Element({ livecellUpdate: 'field:rows.expanded', livecellUpdateValue: '{"$toggle":"r1"}' })
  const clicked = harness.fire('click', button)
  expect(clicked.defaultPrevented).toBe(true)
  const checkbox = new Input({ livecellUpdate: 'field:rows.selected', livecellUpdateValue: '{"$toggle":"r2"}' })
  checkbox.type = 'checkbox'
  harness.fire('click', checkbox)
  harness.fire('change', checkbox)
  expect(harness.updates).toStrictEqual([
    ['page-a', 'field:rows.expanded', { $toggle: 'r1' }, button],
    ['page-a', 'field:rows.selected', { $toggle: 'r2' }, checkbox],
  ])
  expect(harness.calls).toStrictEqual([])
})

it('data-livecell-update 没有值时报错，忙碌中时忽略，两种情况都不发送', () => {
  const harness = setup()
  harness.fire('click', new Element({ livecellUpdate: 'field:rows.expanded' }))
  expect(harness.errors.length).toBe(1)
  harness.fire('click', new Element({ livecellUpdate: 'field:rows.expanded', livecellUpdateValue: 'true', kxedBusy: 'true' }))
  expect(harness.updates).toStrictEqual([])
})

it('快捷键绑定按 SDUI 语法匹配，不可用的按键不匹配', () => {
  const key = (value: string, modifiers: Partial<Parameters<typeof matchesShortcut>[1]> = {}) => ({ key: value, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...modifiers })
  expect(matchesShortcut('mod+s', key('s', { metaKey: true }))).toBe(true)
  expect(matchesShortcut('mod+s', key('S', { ctrlKey: true }))).toBe(true)
  expect(matchesShortcut('mod+s', key('s'))).toBe(false)
  expect(matchesShortcut('shift+d', key('D', { shiftKey: true }))).toBe(true)
  expect(matchesShortcut('escape', key('Escape'))).toBe(true)
  expect(matchesShortcut("mod+'", key("'", { metaKey: true }))).toBe(false)
  expect(matchesShortcut('ctrl', key('Control', { ctrlKey: true }))).toBe(false)
})
