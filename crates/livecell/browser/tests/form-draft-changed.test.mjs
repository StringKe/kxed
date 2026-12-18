import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { restoreFormDraft, saveFormDraft } from '../client/form-draft.ts'
import { bootDocument, FakeElement } from './support/expired-harness.mjs'

test('a draft carries only the fields the user changed, so the reload keeps newer server values in untouched fields', () => {
  const store = new Map()
  const storage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  }
  class FakeInput extends FakeElement {
    constructor(name, value, defaultValue) {
      super('input')
      this.type = 'text'
      this.name = name
      this.value = value
      this.defaultValue = defaultValue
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
  const prevInput = globalThis.HTMLInputElement
  const prevEvent = globalThis.Event
  globalThis.HTMLInputElement = FakeInput
  globalThis.Event = class {
    constructor(type) {
      this.type = type
    }
  }

  try {
    const first = bootDocument()
    globalThis.document.documentElement = { lang: 'en' }
    globalThis.window.location = { pathname: '/orders/7', search: '', reload: () => {} }
    globalThis.window.sessionStorage = storage
    const note = new FakeInput('note', 'typed by the user', '')
    const status = new FakeInput('status', 'draft', 'draft')
    first.body.querySelectorAll = () => [note, status]
    assert.equal(saveFormDraft(globalThis.document), true)

    // 重载后 status 已被别处改成 shipped：没碰过的字段不能被回填成旧值，也不能触发 input/change。
    const second = bootDocument()
    globalThis.document.documentElement = { lang: 'en' }
    globalThis.window.location = { pathname: '/orders/7', search: '', reload: () => {} }
    globalThis.window.sessionStorage = storage
    const freshNote = new FakeInput('note', '', '')
    const freshStatus = new FakeInput('status', 'shipped', 'shipped')
    second.body.querySelectorAll = () => [freshNote, freshStatus]
    assert.equal(restoreFormDraft(globalThis.document), 1)
    assert.equal(freshNote.value, 'typed by the user')
    assert.equal(freshStatus.value, 'shipped')
    assert.deepEqual(freshStatus.dispatched, [])
  } finally {
    globalThis.HTMLInputElement = prevInput
    globalThis.Event = prevEvent
  }
})
