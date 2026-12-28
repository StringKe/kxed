import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { restoreFormDraft, saveFormDraft } from '../../src/client/form-draft.ts'
import { bootDocument, FakeElement } from './support/expired-harness.mjs'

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

test('a draft carries only the fields the user changed, so the reload keeps newer server values in untouched fields', () => {
  const storage = memoryStorage()
  const note = new FakeInput('note', 'typed by the user', '')
  const status = new FakeInput('status', 'draft', 'draft')
  assert.equal(
    withPage(storage, '', [note, status], () => saveFormDraft(globalThis.document)),
    true,
  )

  // 重载后 status 已被别处改成 shipped：没碰过的字段不能被回填成旧值，也不能触发 input/change。
  const freshNote = new FakeInput('note', '', '')
  const freshStatus = new FakeInput('status', 'shipped', 'shipped')
  assert.equal(
    withPage(storage, '', [freshNote, freshStatus], () => restoreFormDraft(globalThis.document)),
    1,
  )
  assert.equal(freshNote.value, 'typed by the user')
  assert.equal(freshStatus.value, 'shipped')
  assert.deepEqual(freshStatus.dispatched, [])
})

test('a draft saved by one signed-in viewer is dropped when another viewer opens the same path', () => {
  const storage = memoryStorage()
  const typed = new FakeInput('note', 'written by A', '')
  assert.equal(
    withPage(storage, 'viewer-a', [typed], () => saveFormDraft(globalThis.document)),
    true,
  )

  const other = new FakeInput('note', '', '')
  assert.equal(
    withPage(storage, 'viewer-b', [other], () => restoreFormDraft(globalThis.document)),
    0,
  )
  assert.equal(other.value, '')
  assert.deepEqual(other.dispatched, [])
  assert.equal(storage.store.size, 0, 'the mismatched draft is discarded, not left for later')

  const owner = new FakeInput('note', '', '')
  assert.equal(
    withPage(storage, 'viewer-a', [owner], () => restoreFormDraft(globalThis.document)),
    0,
    'once another viewer has opened the path, the draft is gone for its author too',
  )
})

test('the author gets the draft back after signing in again, but one-time codes and card numbers are never stored', () => {
  const storage = memoryStorage()
  const note = new FakeInput('note', 'written by A', '')
  const code = new FakeInput('otp', '123456', '', 'one-time-code')
  const card = new FakeInput('card', '4111111111111111', '', 'billing cc-number')
  withPage(storage, 'viewer-a', [note, code, card], () => saveFormDraft(globalThis.document))
  const saved = [...storage.store.values()].join('')
  assert.equal(saved.includes('123456'), false)
  assert.equal(saved.includes('4111111111111111'), false)

  const freshNote = new FakeInput('note', '', '')
  assert.equal(
    withPage(storage, 'viewer-a', [freshNote], () => restoreFormDraft(globalThis.document)),
    1,
  )
  assert.equal(freshNote.value, 'written by A')
})
