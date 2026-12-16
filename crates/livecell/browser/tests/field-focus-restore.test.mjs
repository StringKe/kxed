import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { captureFieldFocus, restoreFieldFocus } from '../client/page-restore.ts'

// 换页整根替换后，正在输入的无 key 字段（表格搜索框）要按 model 路径认回焦点与光标。
class FakeElement {
  constructor(model) {
    this.model = model
    this.focused = false
    this.range = null
    this.selectionStart = 2
    this.selectionEnd = 2
    this.type = 'search'
  }
  getAttribute(name) {
    return name === 'data-livecell-model' ? this.model : null
  }
  focus() {
    document.activeElement = this
    this.focused = true
  }
  setSelectionRange(start, end) {
    this.range = [start, end]
  }
}

const body = {}
const root = (...inputs) => ({
  contains: (node) => inputs.includes(node),
  querySelector: (selector) => inputs.find((input) => selector === `[data-livecell-model="${input.model}"]`) ?? null,
})

globalThis.HTMLElement = FakeElement
globalThis.HTMLInputElement = FakeElement
globalThis.HTMLTextAreaElement = class {}
globalThis.document = { body, activeElement: body }

test('换页后按 model 路径把焦点和光标还给新根里的同名输入', () => {
  const before = new FakeElement('field:$table.users.search')
  document.activeElement = before
  const captured = captureFieldFocus(root(before))
  document.activeElement = body
  const after = new FakeElement('field:$table.users.search')
  restoreFieldFocus(root(after), captured)
  assert.equal(document.activeElement, after)
  assert.deepEqual(after.range, [2, 2])
})

test('焦点已落在别处时不抢焦点', () => {
  const before = new FakeElement('field:a')
  document.activeElement = before
  const captured = captureFieldFocus(root(before))
  const other = new FakeElement('field:b')
  document.activeElement = other
  restoreFieldFocus(root(new FakeElement('field:a')), captured)
  assert.equal(document.activeElement, other)
})
