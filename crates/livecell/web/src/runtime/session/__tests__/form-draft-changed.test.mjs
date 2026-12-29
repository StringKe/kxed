import { expect, it } from 'vite-plus/test'
import { restoreFormDraft, saveFormDraft } from '../form-draft'
import { bootDocument, FakeElement } from './expired-harness.mjs'

function memoryStorage() {
  const store = new Map()
  return {
    store,
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  }
}

class FakeInput extends FakeElement {
  constructor(name, value, defaultValue, autocomplete = '') {
    super('input')
    this.type = 'text'
    this.name = name
    this.value = value
    this.defaultValue = defaultValue
    this.autocomplete = autocomplete
    this.disabled = false
    this.readOnly = false
    this.dispatched = []
  }
  hasAttribute() {
    return false
  }
  matches() {
    return false
  }
  closest() {
    return null
  }
  dispatchEvent(event) {
    this.dispatched.push(event.type)
    return true
  }
}

// 同一标签页里按 path 重载：`viewer` 是服务端在页面根节点上渲染的身份标识。
function withPage(storage, viewer, controls, run) {
  const prevInput = globalThis.HTMLInputElement
  const prevEvent = globalThis.Event
  globalThis.HTMLInputElement = FakeInput
  globalThis.Event = class {
    constructor(type) {
      this.type = type
    }
  }
  try {
    const page = bootDocument(viewer ? { livecellViewer: viewer } : {})
    globalThis.document.documentElement = { lang: 'en' }
    globalThis.window.location = { pathname: '/orders/7', search: '', reload: () => {} }
    globalThis.window.sessionStorage = storage
    page.body.querySelectorAll = () => controls
    return run()
  } finally {
    globalThis.HTMLInputElement = prevInput
    globalThis.Event = prevEvent
  }
}

it('草稿只带用户改过的字段，重载后没碰过的字段保留服务端的新值', () => {
  const storage = memoryStorage()
  const note = new FakeInput('note', 'typed by the user', '')
  const status = new FakeInput('status', 'draft', 'draft')
  expect(withPage(storage, '', [note, status], () => saveFormDraft(globalThis.document))).toBe(true)

  // 重载后 status 已被别处改成 shipped：没碰过的字段不能被回填成旧值，也不能触发 input/change。
  const freshNote = new FakeInput('note', '', '')
  const freshStatus = new FakeInput('status', 'shipped', 'shipped')
  expect(withPage(storage, '', [freshNote, freshStatus], () => restoreFormDraft(globalThis.document))).toBe(1)
  expect(freshNote.value).toBe('typed by the user')
  expect(freshStatus.value).toBe('shipped')
  expect(freshStatus.dispatched).toStrictEqual([])
})

it('一个登录者存下的草稿，在另一个登录者打开同一路径时丢弃', () => {
  const storage = memoryStorage()
  const typed = new FakeInput('note', 'written by A', '')
  expect(withPage(storage, 'viewer-a', [typed], () => saveFormDraft(globalThis.document))).toBe(true)

  const other = new FakeInput('note', '', '')
  expect(withPage(storage, 'viewer-b', [other], () => restoreFormDraft(globalThis.document))).toBe(0)
  expect(other.value).toBe('')
  expect(other.dispatched).toStrictEqual([])
  expect(storage.store.size, '身份不符的草稿直接丢弃，不留到以后').toBe(0)

  const owner = new FakeInput('note', '', '')
  expect(
    withPage(storage, 'viewer-a', [owner], () => restoreFormDraft(globalThis.document)),
    '别的登录者打开过该路径后，原作者的草稿也没有了',
  ).toBe(0)
})

it('作者重新登录后能取回草稿，一次性验证码与卡号从不存储', () => {
  const storage = memoryStorage()
  const note = new FakeInput('note', 'written by A', '')
  const code = new FakeInput('otp', '123456', '', 'one-time-code')
  const card = new FakeInput('card', '4111111111111111', '', 'billing cc-number')
  withPage(storage, 'viewer-a', [note, code, card], () => saveFormDraft(globalThis.document))
  const saved = [...storage.store.values()].join('')
  expect(saved.includes('123456')).toBe(false)
  expect(saved.includes('4111111111111111')).toBe(false)

  const freshNote = new FakeInput('note', '', '')
  expect(withPage(storage, 'viewer-a', [freshNote], () => restoreFormDraft(globalThis.document))).toBe(1)
  expect(freshNote.value).toBe('written by A')
})
