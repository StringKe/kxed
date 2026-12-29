import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { lastRemovable, tagRemovePlugin } from '../tag-remove'

test('Backspace on a picker trigger clicks the last enabled tag remove key and nothing else', () => {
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

  assert.equal(press({}), true)
  assert.deepEqual(clicks, ['europe'], '禁用的已选项跳过，删掉最后一个可移除的')
  assert.equal(press({ target: { id: 'region-search' } }), false, '树面板里的搜索框退格不删已选项')
  assert.equal(press({ key: 'Delete' }), false)
  assert.equal(press({ metaKey: true }), false)
  assert.deepEqual(clicks, ['europe'])
  assert.equal(lastRemovable(null), null)
  vi.unstubAllGlobals()
})
