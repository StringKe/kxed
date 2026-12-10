import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { announceExpired, resetAutoReloadGuardForTest } from '../client/expired-notice.ts'
import { restoreFormDraft, saveFormDraft, TOAST_DURATION_MS } from '../client/form-draft.ts'

class FakeElement {
  constructor(tag) {
    this.tagName = tag.toUpperCase()
    this.attributes = new Map()
    this.listeners = new Map()
    this.children = []
    this.dataset = {}
    this.style = {}
    this.offsetHeight = 0
    this.textContent = ''
  }

  setAttribute(name, value) {
    this.attributes.set(name, value)
  }

  getAttribute(name) {
    return this.attributes.get(name) ?? null
  }

  removeAttribute(name) {
    this.attributes.delete(name)
  }

  querySelector(selector) {
    if (selector === '.kxed-notifications') return this.find('kxed-notifications')
    return null
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  append(...children) {
    this.children.push(...children)
    for (const child of children) {
      child.parentElement = this
      if (child.id) registry.set(child.id, child)
    }
  }

  remove() {
    if (this.parentElement) {
      this.parentElement.children = this.parentElement.children.filter((child) => child !== this)
      this.parentElement = null
    }
    if (this.id) registry.delete(this.id)
  }

  focus() {
    focused = this
  }

  find(className) {
    for (const child of this.children) {
      if (String(child.className).split(' ').includes(className)) return child
      const nested = child.find(className)
      if (nested) return nested
    }
    return null
  }
}

let registry = new Map()
let focused = null

function bootDocument(expiredText = {}) {
  resetAutoReloadGuardForTest()
  const events = []
  const reloads = []
  registry = new Map()
  focused = null
  const root = new FakeElement('main')
  Object.assign(root.dataset, { livecellPage: 'page-a' }, expiredText)
  const body = new FakeElement('body')
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
      this.cancelable = Boolean(options.cancelable)
      this.defaultPrevented = false
    }

    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true
    }
  }
  globalThis.document = {
    body,
    createElement: (tag) => new FakeElement(tag),
    getElementById: (id) => registry.get(id) ?? null,
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
  }
  const listeners = []
  globalThis.window = {
    location: { reload: () => reloads.push(true) },
    addEventListener: (name, handler) => listeners.push({ name, handler }),
    dispatchEvent(event) {
      events.push(event)
      for (const listener of listeners) if (listener.name === event.type) listener.handler(event)
      return !event.defaultPrevented
    },
  }
  return { events, reloads, root, body }
}

const notices = (body) => body.children.filter((child) => child.getAttribute('role') === 'alertdialog')
const banners = (body) => body.children.filter((child) => child.className === 'kxed-expired-banner')

test('a clean expired page silently auto-reloads instead of showing a blocking modal', () => {
  const { events, reloads, root, body } = bootDocument()
  announceExpired('gone')

  assert.deepEqual(
    events.map((event) => [event.type, event.detail, event.cancelable]),
    [['livecell:expired', { reason: 'gone' }, true]],
  )
  assert.equal(reloads.length, 1, 'clean page reloads silently on server restart')
  assert.equal(notices(body).length, 0, 'never renders blocking alertdialog overlay')
  assert.equal(banners(body).length, 0, 'no banner needed when silently reloading')
  assert.equal(root.getAttribute('inert'), null, 'page is never locked inert')
})

test('repeated expiry within cooldown falls back to a non-blocking banner instead of reload looping', () => {
  const { reloads, root, body } = bootDocument()
  const store = new Map([['kxed:livecell:auto-reload', String(Date.now())]])
  globalThis.window.sessionStorage = {
    getItem: (key) => store.get(key) ?? null,
    setItem: (key, value) => store.set(key, String(value)),
  }

  announceExpired('remount')

  assert.equal(reloads.length, 0, 'cooldown prevents reload loop')
  assert.equal(notices(body).length, 0, 'never locks screen with blocking modal')
  assert.equal(root.getAttribute('inert'), null)
  const [banner] = banners(body)
  assert.ok(banner, 'falls back to non-blocking banner')
  assert.equal(banner.getAttribute('role'), 'status')
  const title = banner.find('kxed-expired-title')
  const message = banner.find('kxed-expired-message')
  assert.equal(banner.getAttribute('aria-labelledby'), title.id)
  assert.equal(banner.getAttribute('aria-describedby'), message.id)
  assert.equal(title.textContent, 'This page has expired')
  const reload = banner.find('kxed-expired-reload')
  assert.equal(reload.textContent, 'Reload')
  assert.equal(reload.className, 'kxed-button kxed-color-primary kxed-expired-reload')
  reload.listeners.get('click')()
  assert.equal(reloads.length, 1)
})

test('text on the page root overrides the built-in copy on the fallback banner', () => {
  const { body } = bootDocument({ livecellExpiredTitle: '页面已失效', livecellExpiredMessage: '请重新加载页面。', livecellExpiredAction: '重新加载' })
  announceExpired('unauthorized')
  const [banner] = banners(body)

  assert.ok(banner)
  assert.equal(banner.find('kxed-expired-title').textContent, '页面已失效')
  assert.equal(banner.find('kxed-expired-message').textContent, '请重新加载页面。')
  assert.equal(banner.find('kxed-expired-reload').textContent, '重新加载')
})

test('an application that prevents the default keeps its own UI without auto-reloading', () => {
  const { events, reloads, root, body } = bootDocument()
  window.addEventListener('livecell:expired', (event) => event.preventDefault())
  announceExpired('gone')

  assert.equal(events.length, 1)
  assert.equal(reloads.length, 0)
  assert.equal(notices(body).length, 0)
  assert.equal(banners(body).length, 0)
  assert.equal(root.getAttribute('inert'), null)
})

test('repeated expiry reports every event but shows at most a single banner', () => {
  const { events, body } = bootDocument()
  announceExpired('unauthorized')
  announceExpired('gone')

  assert.deepEqual(
    events.map((event) => event.detail),
    [{ reason: 'unauthorized' }, { reason: 'gone' }],
  )
  assert.equal(banners(body).length, 1)
})

test('a page with a dirty form shows a non-blocking banner instead of locking the page', () => {
  const { reloads, root, body } = bootDocument()
  const dirtyFlag = new FakeElement('div')
  globalThis.document.querySelector = (selector) => {
    if (selector === '[data-livecell-page]') return root
    if (selector.includes('data-livecell-dirty="true"')) return dirtyFlag
    return null
  }

  announceExpired('gone')

  assert.equal(notices(body).length, 0, 'must not render blocking alertdialog overlay')
  assert.equal(root.getAttribute('inert'), null, 'dirty page must remain interactive for copying drafts')
  assert.equal(focused, null, 'must not steal focus away from user input')

  const banner = body.children.find((child) => child.className === 'kxed-expired-banner')
  assert.ok(banner, 'non-blocking banner is attached')
  assert.equal(banner.getAttribute('role'), 'status')
  assert.equal(banner.getAttribute('aria-modal'), null)
  assert.equal(banner.style.position, undefined, 'CSS controls banner positioning')
  assert.equal(banner.style.right, undefined, 'CSS controls banner horizontal alignment')
  assert.equal(banner.style.bottom, undefined, 'CSS controls banner vertical offset')
  assert.equal(banner.style.zIndex, undefined, 'CSS token controls banner z-index')
  assert.equal(banner.style.maxWidth, undefined, 'CSS controls banner max-width')

  const reload = banner.find('kxed-expired-reload')
  const dismiss = banner.find('kxed-expired-dismiss')
  assert.ok(reload && dismiss, 'banner provides reload and dismiss buttons')

  reload.listeners.get('click')()
  assert.equal(reloads.length, 1)

  dismiss.listeners.get('click')()
  assert.equal(body.children.includes(banner), false, 'dismiss removes the banner')
})

test('a page with an edited textarea or focused input shows the non-blocking banner without stealing focus', () => {
  const { root, body } = bootDocument()
  class FakeTextArea extends FakeElement {
    constructor() {
      super('textarea')
      this.defaultValue = ''
      this.value = 'unsaved draft'
      this.disabled = false
      this.readOnly = false
    }
  }
  const draft = new FakeTextArea()
  body.querySelector = () => null
  body.querySelectorAll = (selector) => (selector.includes('textarea') ? [draft] : [])
  const prevTextArea = globalThis.HTMLTextAreaElement
  globalThis.HTMLTextAreaElement = FakeTextArea
  globalThis.document.activeElement = draft
  try {
    announceExpired('gone')
    assert.equal(notices(body).length, 0)
    assert.equal(root.getAttribute('inert'), null)
    assert.equal(focused, null)
    assert.ok(body.children.some((child) => child.className === 'kxed-expired-banner'))
  } finally {
    globalThis.HTMLTextAreaElement = prevTextArea
  }
})

test('custom Select hidden carrier change triggers non-blocking banner, saves draft on reload, and restores draft with toast', () => {
  const store = new Map()
  const storage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  }

  class FakeInput extends FakeElement {
    constructor({ type = 'text', name = '', value = '', defaultValue = '', checked = false, defaultChecked = false, attrs = {}, dataset = {} } = {}) {
      super('input')
      this.type = type
      this.name = name
      this.value = value
      this.defaultValue = defaultValue
      this.checked = checked
      this.defaultChecked = defaultChecked
      this.disabled = false
      this.readOnly = false
      this.dataset = dataset
      this.dispatched = []
      for (const [k, v] of Object.entries(attrs)) this.setAttribute(k, v)
    }

    hasAttribute(name) {
      return this.attributes.has(name)
    }

    matches() {
      return false
    }

    closest() {
      return null
    }

    dispatchEvent(ev) {
      this.dispatched.push(ev.type)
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
    const { reloads, body } = bootDocument()
    globalThis.document.documentElement = { lang: 'zh-CN' }
    globalThis.window.location = { pathname: '/admin/targets/create', search: '', reload: () => reloads.push(true) }
    globalThis.window.sessionStorage = storage

    const selectHidden = new FakeInput({
      type: 'hidden',
      name: 'kind',
      value: '9nice',
      defaultValue: '',
      attrs: { 'data-livecell-model': 'field:kind' },
      dataset: { livecellModel: 'field:kind' },
    })
    const codeInput = new FakeInput({ type: 'text', name: 'code', value: 'promo-01', defaultValue: '' })
    const toggle = new FakeInput({ type: 'checkbox', name: 'enabled', checked: true, defaultChecked: false })
    const ev1 = new FakeInput({ type: 'checkbox', name: 'events', value: 'visit', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    const ev2 = new FakeInput({ type: 'checkbox', name: 'events', value: 'register', checked: false, defaultChecked: true, dataset: { livecellValue: 'array' } })

    const controls = [selectHidden, codeInput, toggle, ev1, ev2]
    body.querySelectorAll = (selector) => (selector.includes('input') ? controls : [])

    // 仅改了自定义 Select 的 hidden input 也能触发非阻塞横幅而不是全屏弹窗。
    codeInput.value = ''
    toggle.checked = false
    ev2.checked = true
    announceExpired('gone')
    assert.equal(notices(body).length, 0, 'custom hidden carrier change must not show blocking modal')
    const banner = body.children.find((child) => child.className === 'kxed-expired-banner')
    assert.ok(banner, 'non-blocking banner shown for dirty custom Select')

    // 填入更多草稿并点击「重新加载」，草稿写入 sessionStorage。
    codeInput.value = 'promo-01'
    toggle.checked = true
    ev2.checked = false
    banner.find('kxed-expired-reload').listeners.get('click')()
    assert.equal(reloads.length, 1)
    assert.equal(store.has('kxed:form-draft:/admin/targets/create'), true)

    // 模拟刷新后全新表单 DOM，调用 restoreFormDraft 自动恢复并弹出提示条，且草稿一次性消费。
    const fresh = bootDocument()
    globalThis.document.documentElement = { lang: 'zh-CN' }
    globalThis.window.location = { pathname: '/admin/targets/create', search: '', reload: () => {} }
    globalThis.window.sessionStorage = storage

    const freshSelect = new FakeInput({
      type: 'hidden',
      name: 'kind',
      value: '',
      defaultValue: '',
      attrs: { 'data-livecell-model': 'field:kind' },
      dataset: { livecellModel: 'field:kind' },
    })
    const freshCode = new FakeInput({ type: 'text', name: 'code', value: '', defaultValue: '' })
    const freshToggle = new FakeInput({ type: 'checkbox', name: 'enabled', checked: false, defaultChecked: false })
    const freshEv1 = new FakeInput({ type: 'checkbox', name: 'events', value: 'visit', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    const freshEv2 = new FakeInput({ type: 'checkbox', name: 'events', value: 'register', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    fresh.body.querySelectorAll = (selector) => (selector.includes('input') ? [freshSelect, freshCode, freshToggle, freshEv1, freshEv2] : [])

    const restored = restoreFormDraft(globalThis.document)
    assert.equal(restored, 4)
    assert.equal(freshSelect.value, '9nice')
    assert.equal(freshCode.value, 'promo-01')
    assert.equal(freshToggle.checked, true)
    assert.equal(freshEv1.checked, true)
    assert.equal(freshEv2.checked, false)
    assert.equal(fresh.root.getAttribute('data-kxed-form-dirty'), 'true')
    assert.equal(store.has('kxed:form-draft:/admin/targets/create'), false, 'draft must be consumed once')
    const stack = fresh.body.find('kxed-notifications')
    assert.ok(stack, 'draft restored toast is mounted in notificationStack')
    const toast = stack.find('kxed-draft-restored-toast')
    assert.ok(toast, 'draft restored toast is shown')
    assert.equal(toast.style.zIndex, undefined, 'must not override z-index inline')
    assert.equal(toast.find('kxed-command-notice-title').textContent, '已恢复刷新前填写的草稿')
    const closeBtn = toast.find('kxed-close-button')
    assert.equal(closeBtn.getAttribute('aria-label'), '关闭')
    assert.equal(saveFormDraft(globalThis.document), true)

    // Clicking the undo/discard draft button restores original pre-draft values and clears dirty marker
    const discardBtn = toast.find('kxed-button')
    assert.equal(discardBtn.textContent, '撤销草稿')
    fresh.root.querySelectorAll = () => []
    globalThis.document.querySelectorAll = (sel) => (sel.includes('data-kxed-form-dirty') ? [fresh.root] : [])
    discardBtn.listeners.get('click')()
    assert.equal(freshSelect.value, '')
    assert.equal(freshCode.value, '')
    assert.equal(freshToggle.checked, false)
    assert.equal(freshEv2.checked, true)
    assert.equal(fresh.root.getAttribute('data-kxed-form-dirty'), null)
    assert.equal(stack.find('kxed-draft-restored-toast'), null)
  } finally {
    globalThis.HTMLInputElement = prevInput
    globalThis.Event = prevEvent
  }
})

test('draft restored toast waits 8000ms and pauses countdown while hovered or focused', () => {
  vi.useFakeTimers()
  const store = new Map()
  const storage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(k, String(v)),
    removeItem: (k) => store.delete(k),
  }
  class FakeInput extends FakeElement {
    constructor(name, value) {
      super('input')
      this.type = 'text'
      this.name = name
      this.value = value
      this.defaultValue = ''
      this.disabled = false
      this.readOnly = false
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
    dispatchEvent() {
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
    assert.equal(TOAST_DURATION_MS, 8000)

    const bootWithDraft = () => {
      store.set('kxed:form-draft:/form', JSON.stringify({ savedAt: Date.now(), entries: { 'name:title': { kind: 'value', value: 'Saved' } } }))
      const env = bootDocument()
      globalThis.document.documentElement = { lang: 'zh-CN' }
      globalThis.window.location = { pathname: '/form', search: '', reload: () => {} }
      globalThis.window.sessionStorage = storage
      const input = new FakeInput('title', '')
      env.body.querySelectorAll = (sel) => (sel.includes('input') ? [input] : [])
      assert.equal(restoreFormDraft(globalThis.document), 1)
      const stack = env.body.find('kxed-notifications')
      const toast = stack.find('kxed-draft-restored-toast')
      assert.ok(toast)
      return { stack, toast }
    }

    // Hover pauses countdown beyond 10s, mouseleave resumes remaining time
    const hoverCase = bootWithDraft()
    vi.advanceTimersByTime(3000)
    assert.ok(hoverCase.stack.find('kxed-draft-restored-toast'))
    hoverCase.toast.listeners.get('mouseenter')()
    vi.advanceTimersByTime(12_000)
    assert.ok(hoverCase.stack.find('kxed-draft-restored-toast'), 'must stay visible while hovered')
    hoverCase.toast.listeners.get('mouseleave')()
    vi.advanceTimersByTime(4900)
    assert.ok(hoverCase.stack.find('kxed-draft-restored-toast'), 'must wait for remaining 5000ms')
    vi.advanceTimersByTime(200)
    assert.equal(hoverCase.stack.find('kxed-draft-restored-toast'), null)

    // Focus pauses countdown beyond 10s, focusout resumes remaining time
    const focusCase = bootWithDraft()
    vi.advanceTimersByTime(2000)
    focusCase.toast.listeners.get('focusin')()
    vi.advanceTimersByTime(12_000)
    assert.ok(focusCase.stack.find('kxed-draft-restored-toast'), 'must stay visible while focused')
    focusCase.toast.listeners.get('focusout')({})
    vi.advanceTimersByTime(5900)
    assert.ok(focusCase.stack.find('kxed-draft-restored-toast'))
    vi.advanceTimersByTime(200)
    assert.equal(focusCase.stack.find('kxed-draft-restored-toast'), null)
  } finally {
    vi.useRealTimers()
    globalThis.HTMLInputElement = prevInput
    globalThis.Event = prevEvent
  }
})
