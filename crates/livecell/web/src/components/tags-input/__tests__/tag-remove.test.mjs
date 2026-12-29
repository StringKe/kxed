import { expect, it, vi } from 'vite-plus/test'
import { lastRemovable, tagRemovePlugin } from '../tag-remove'

it('在选择器触发键上按 Backspace 只点击最后一个可用标签的移除键', () => {
  const clicks = []
  const key = (name, disabled = false) => ({ hasAttribute: (attribute) => attribute === 'disabled' && disabled, click: () => clicks.push(name) })
  const tags = { querySelectorAll: (selector) => (selector === '.kxed-tag-close' ? [key('asia'), key('europe'), key('locked', true)] : []) }
  vi.stubGlobal('document', { getElementById: (id) => (id === 'region-tags' ? tags : null), addEventListener: () => {}, removeEventListener: () => {} })
  const trigger = { id: 'region' }
  let keydown
  tagRemovePlugin.setup({ directive: (_name, _events, callback) => ((keydown = callback), () => {}), hook: () => () => {} })
  const press = (event) => {
    let prevented = false
    keydown(trigger, { key: 'Backspace', target: trigger, defaultPrevented: false, preventDefault: () => (prevented = true), ...event }, 'region-tags')
    return prevented
  }

  expect(press({})).toBe(true)
  expect(clicks, '禁用的已选项跳过，删掉最后一个可移除的').toStrictEqual(['europe'])
  expect(press({ target: { id: 'region-search' } }), '树面板里的搜索框退格不删已选项').toBe(false)
  expect(press({ key: 'Delete' })).toBe(false)
  expect(press({ metaKey: true })).toBe(false)
  expect(clicks).toStrictEqual(['europe'])
  expect(lastRemovable(null)).toBe(null)
  vi.unstubAllGlobals()
})
