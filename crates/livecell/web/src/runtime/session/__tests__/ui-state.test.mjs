import { expect, it } from 'vite-plus/test'
import { KxedUiState, OFFLINE_DELAY_MS } from '../ui-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { FIELD, guardedPage } from './guarded-page.mjs'

it('UI 状态把 DOM 写入合并到动画帧里', () => {
  const documentListeners = new Map()
  const windowListeners = new Map()
  const frames = []

  class FakeElement {
    constructor(dataset = {}) {
      this.dataset = dataset
      this.hidden = false
      this.attributes = new Map()
      this.classes = new Set()
      this.classList = { toggle: (name, active) => (active ? this.classes.add(name) : this.classes.delete(name)) }
    }

    closest(selector) {
      return selector === FIELD && this.dataset.livecellModel ? this : null
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
  }

  const loading = new FakeElement({ livecellTarget: 'save', livecellClass: 'active' })
  const dirty = new FakeElement({ livecellTarget: 'name' })
  const offline = new FakeElement()
  globalThis.Element = FakeElement
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = {
    addEventListener(name, handler) {
      documentListeners.set(name, handler)
    },
    querySelectorAll(selector) {
      if (selector === '[data-livecell-loading]') return [loading]
      if (selector === '[data-livecell-dirty]') return [dirty]
      if (selector === '[data-livecell-offline]') return [offline]
      return []
    },
    querySelector() {
      return null
    },
  }
  const timers = new Map()
  globalThis.window = {
    Alpine: { morph() {}, magic() {} },
    location: { href: 'http://localhost/' },
    addEventListener(name, handler) {
      windowListeners.set(name, handler)
    },
    dispatchEvent() {
      return true
    },
    setTimeout(callback, ms) {
      timers.set(timers.size + 1, { callback, ms })
      return timers.size
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  }
  const elapse = () => {
    const due = [...timers.values()]
    timers.clear()
    for (const { callback } of due) callback()
  }
  globalThis.requestAnimationFrame = (callback) => {
    frames.push(callback)
    return frames.length
  }
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const emitHook = (name, detail) => hooks.emit(name, detail)

  emitHook('message.sent', { event_id: 'one', target: 'save' })
  emitHook('message.sent', { event_id: 'two', target: 'save' })
  expect(frames.length).toBe(1)
  frames.shift()(0)
  expect(loading.hidden).toBe(false)
  expect(loading.classes.has('active')).toBe(true)
  expect(offline.hidden, '首次握手之前页面不算离线').toBe(true)

  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  expect(frames.length).toBe(1)
  frames.shift()(0)
  expect(dirty.hidden).toBe(false)

  // Repeated inputs on an already-dirty field must not schedule redundant animation frames.
  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  documentListeners.get('change')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  expect(frames.length).toBe(0)

  // Input on a distinct field schedules a frame.
  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:email' }) })
  expect(frames.length).toBe(1)
  frames.shift()(0)

  emitHook('message.received', { event_id: 'one' })
  emitHook('message.received', { event_id: 'two' })
  expect(frames.length).toBe(1)
  frames.shift()(0)
  expect(loading.hidden).toBe(true)

  windowListeners.get('livecell:disconnected')()
  expect(frames.length, '短于延迟的断线不改变任何东西').toBe(0)
  windowListeners.get('livecell:connected')()
  frames.shift()(0)
  elapse()
  expect(offline.hidden).toBe(true)

  windowListeners.get('livecell:disconnected')()
  expect([...timers.values()].map(({ ms }) => ms)).toStrictEqual([OFFLINE_DELAY_MS])
  elapse()
  frames.shift()(0)
  expect(offline.hidden).toBe(false)
  windowListeners.get('livecell:connected')()
  frames.shift()(0)
  expect(offline.hidden).toBe(true)
})

it('声明了离开守卫时，只在输入未保存期间注册 beforeunload', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  documentListeners.get('input')({ target: field(null) })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  page.guard = new FakeElement({ livecellConfirmLeave: '' })
  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(true)

  hooks.emit('message.sent', { event_id: 'one', target: 'field:title' })
  hooks.emit('message.received', { event_id: 'one' })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  page.guard.setAttribute('data-kxed-unsaved', '')
  windowListeners.get('livecell:connected')()
  flush()
  expect(windowListeners.has('beforeunload')).toBe(true)

  hooks.emit('page.changed', { from: 'a', to: 'b' })
  page.guard = null
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)
})

it('守卫表单里的非 live 字段，要等带着它的操作批次收到应答才算已保存', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  page.guard = new FakeElement({ livecellConfirmLeave: '' })
  documentListeners.get('input')({ target: field(page.guard, { livecellBind: 'field:amount' }) })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(true)

  hooks.emit('message.sent', { event_id: 'other', target: 'field:title', updates: [] })
  hooks.emit('message.received', { event_id: 'other' })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(true)

  hooks.emit('message.sent', { event_id: 'save', target: 'save', updates: [{ path: 'field:amount', value: '7' }] })
  hooks.emit('message.received', { event_id: 'save' })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)
})

// 超时与断线不是回执：服务端没收到值，守卫留到同一路径的后续批次回执。
for (const [kind, dataset, outgoing] of /** @type {Array<[string, object, object]>} */ ([
  ['批次携带的非 live 字段', { livecellBind: 'field:amount' }, { event_id: 'save', target: 'save', updates: [{ path: 'field:amount', value: '7' }] }],
  ['live 字段更新', { livecellModel: 'field:title' }, { event_id: 'save', target: 'field:title', updates: [{ path: 'field:title', value: 'Desk' }] }],
])) {
  it(`${kind}失败时保留离开守卫，直到同一路径的后续批次收到应答`, () => {
    const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click } = guardedPage()
    page.guard = new FakeElement({ livecellConfirmLeave: '' })
    documentListeners.get('input')({ target: field(page.guard, dataset) })
    hooks.emit('message.sent', outgoing)
    hooks.emit('message.failed', { eventId: 'save', target: outgoing.target, error: new Error('Livecell command timed out') })
    flush()
    expect(windowListeners.has('beforeunload')).toBe(true)
    const link = new FakeElement()
    link.href = 'http://localhost/notes'
    expect(click(link).defaultPrevented).toBe(true)
    expect(page.body.children.find((child) => child.id === 'lc-livecell-leave')).toBeTruthy()
    page.body.children[0].find('kxed-color-primary').listeners.get('click')()

    hooks.emit('message.sent', { ...outgoing, event_id: 'retry' })
    hooks.emit('message.received', { event_id: 'retry' })
    flush()
    expect(windowListeners.has('beforeunload')).toBe(false)
  })
}

function unsavedForm() {
  const harness = guardedPage()
  const { FakeElement, documentListeners, page, flush, field } = harness
  page.guard = new FakeElement({
    livecellConfirmLeave: '',
    livecellLeaveMessage: 'Your changes will be lost.',
    livecellLeaveTitle: 'Unsaved changes',
    livecellLeaveStay: 'Stay',
    livecellLeaveDiscard: 'Leave',
  })
  const link = new FakeElement()
  link.href = 'http://localhost/notes'
  link.parent = page.guard
  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  const dialog = () => page.body.children.find((child) => child.id === 'lc-livecell-leave') ?? null
  return { ...harness, link, dialog }
}

it('经链接离开守卫表单时弹出带离开文案的弹窗，焦点落在留下按钮', () => {
  const { FakeElement, page, click, link, dialog } = unsavedForm()
  const anchor = new FakeElement()
  anchor.href = 'http://localhost/notes/create#body'
  expect(click(anchor).defaultPrevented).toBe(false)
  expect(dialog()).toBe(null)

  const blocked = click(link)
  expect(blocked.defaultPrevented).toBe(true)
  expect(blocked.stopped).toBe(true)
  const root = dialog()
  expect(root).toBeTruthy()
  expect([root.tagName, root.attributes.get('role')]).toStrictEqual(['DIALOG', 'alertdialog'])
  const named = (part, attribute) => (root.attributes.get(attribute) === root.find(part).id ? root.find(part).textContent : null)
  expect(named('kxed-modal-heading', 'aria-labelledby')).toBe('Unsaved changes')
  expect(named('kxed-modal-description', 'aria-describedby')).toBe('Your changes will be lost.')
  const footer = root.find('kxed-modal-footer')
  expect(footer.children.map((button) => [button.textContent, button.className])).toStrictEqual([
    ['Leave', 'kxed-button kxed-button-default'],
    ['Stay', 'kxed-button kxed-color-primary'],
  ])
  expect(globalThis.document.activeElement).toBe(footer.children[1])
  expect(page.root.attributes.has('inert')).toBe(true)

  click(link)
  expect(page.body.children.length).toBe(1)
})

it('点留下、按 Escape 或点遮罩时关闭弹窗，页面继续受守卫保护', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  const dismissals = [(root) => root.find('kxed-color-primary').listeners.get('click')(), (root) => root.listeners.get('cancel')({ preventDefault() {} }), (root) => root.find('kxed-modal-backdrop').listeners.get('click')()]
  for (const dismiss of dismissals) {
    expect(click(link).defaultPrevented).toBe(true)
    dismiss(dialog())
    expect(dialog()).toBe(null)
    expect(page.root.attributes.has('inert')).toBe(false)
    expect(globalThis.document.activeElement).toBe(link)
    expect(windowListeners.has('beforeunload')).toBe(true)
  }
  expect(page.followed).toStrictEqual([])
})

it('Tab 与 Shift+Tab 在关闭按钮和弹窗按钮之间正反两个方向循环', () => {
  const { click, link, dialog } = unsavedForm()
  click(link)
  const root = dialog()
  const close = root.find('kxed-modal-close')
  const [leave, stay] = root.find('kxed-modal-footer').children
  const tab = { key: 'Tab', shiftKey: false, defaultPrevented: false, preventDefault: () => (tab.defaultPrevented = true) }
  root.listeners.get('keydown')(tab)
  expect(tab.defaultPrevented).toBe(true)
  expect(globalThis.document.activeElement).toBe(close)
  root.listeners.get('keydown')(tab)
  expect(globalThis.document.activeElement).toBe(leave)
  root.listeners.get('keydown')(tab)
  expect(globalThis.document.activeElement).toBe(stay)
  const back = { key: 'Tab', shiftKey: true, defaultPrevented: false, preventDefault: () => (back.defaultPrevented = true) }
  root.listeners.get('keydown')(back)
  expect(globalThis.document.activeElement).toBe(leave)
  root.listeners.get('keydown')(back)
  expect(globalThis.document.activeElement).toBe(close)
  root.listeners.get('keydown')(back)
  expect(globalThis.document.activeElement).toBe(stay)
})

it('关闭按钮像 Escape 一样关掉离开弹窗，页面继续受守卫保护', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  click(link)
  dialog().find('kxed-modal-close').listeners.get('click')()
  expect(dialog()).toBe(null)
  expect(globalThis.document.activeElement).toBe(link)
  expect(windowListeners.has('beforeunload')).toBe(true)
  expect(page.followed).toStrictEqual([])
})

it('选择离开时绕过守卫重放链接点击，并撤掉 beforeunload', () => {
  const { windowListeners, page, flush, click, link, dialog } = unsavedForm()
  click(link)
  dialog().find('kxed-button-default').listeners.get('click')()
  expect(dialog()).toBe(null)
  expect(page.followed.length).toBe(1)
  expect(page.followed[0].defaultPrevented).toBe(false)
  expect(windowListeners.has('beforeunload')).toBe(false)
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  const detached = unsavedForm()
  detached.click(detached.link)
  detached.link.isConnected = false
  detached.dialog().find('kxed-button-default').listeners.get('click')()
  expect(detached.page.assigned).toStrictEqual(['http://localhost/notes'])
})

it('多列排序链接上 Shift+click 与 Shift+Enter 在未保存表单里仍触发 confirmLeave', () => {
  const { FakeElement, page, click, keydown, link, dialog } = unsavedForm()
  expect(click(link, { shiftKey: true }).defaultPrevented).toBe(false)
  expect(keydown(link, { key: 'Enter', shiftKey: true }).defaultPrevented).toBe(false)
  expect(dialog()).toBe(null)

  const sortLink = new FakeElement({ kxedMultiSortUrl: '/notes?sort=created_at:desc,title:asc' })
  sortLink.href = 'http://localhost/notes?sort=title&dir=asc'
  sortLink.parent = page.guard

  const shiftClicked = click(sortLink, { shiftKey: true })
  expect(shiftClicked.defaultPrevented).toBe(true)
  expect(shiftClicked.stopped).toBe(true)
  expect(dialog()).toBeTruthy()
  dialog().find('kxed-color-primary').listeners.get('click')()
  expect(dialog()).toBe(null)

  const shiftEntered = keydown(sortLink, { key: 'Enter', shiftKey: true })
  expect(shiftEntered.defaultPrevented).toBe(true)
  expect(shiftEntered.stopped).toBe(true)
  expect(dialog()).toBeTruthy()
  dialog().find('kxed-button-default').listeners.get('click')()
  expect(dialog()).toBe(null)
  expect(page.assigned).toStrictEqual(['http://localhost/notes?sort=created_at:desc,title:asc'])
})

it('离开弹窗按弹窗的阶段类名进出场，淡出结束后移除', async () => {
  const { page, click, link, dialog } = unsavedForm()
  let fade
  let cancel
  const finished = new Promise((resolve) => (fade = resolve))
  const cancelled = new Promise((_, reject) => (cancel = reject))
  page.animations = [{ finished }, { finished: cancelled }]
  click(link)
  const root = dialog()
  expect(root.className).toBe('kxed-modal kxed-modal-enter')
  root.find('kxed-color-primary').listeners.get('click')()
  expect(root.className).toBe('kxed-modal kxed-modal-leave kxed-modal-hidden')
  expect(root.inert).toBe(true)
  expect(page.root.attributes.has('inert')).toBe(false)
  expect(globalThis.document.activeElement, '弹窗消失之前，它背后的页面拿不到焦点').not.toBe(link)
  cancel(new Error('cancelled'))
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(dialog(), '单是过渡被取消不会结束淡出').toBe(root)
  fade()
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(dialog()).toBe(null)
  expect(globalThis.document.activeElement).toBe(link)

  click(link)
  dialog().find('kxed-color-primary').listeners.get('click')()
  click(link)
  expect(page.body.children.length, '重新打开时丢掉还在淡出的那一份').toBe(1)
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(globalThis.document.activeElement, '被丢掉的那一份不会把焦点从新弹窗里拉走').toBe(dialog().find('kxed-color-primary'))
})

function installOfflineHarness(docEl, offline, createElement) {
  const windowListeners = new Map()
  const frames = []
  const timers = new Map()
  globalThis.document = {
    documentElement: docEl,
    ...(createElement ? { createElement } : {}),
    addEventListener() {},
    querySelectorAll: (selector) => (selector === '[data-livecell-offline]' ? [offline] : []),
    querySelector: () => null,
  }
  globalThis.window = {
    location: { href: 'http://localhost/' },
    addEventListener: (name, handler) => windowListeners.set(name, handler),
    setTimeout: (callback, ms) => (timers.set(timers.size + 1, { callback, ms }), timers.size),
    clearTimeout: (id) => timers.delete(id),
  }
  globalThis.requestAnimationFrame = (callback) => (frames.push(callback), frames.length)
  globalThis.cancelAnimationFrame = () => {}
  new KxedUiState(new KxedHooks()).start()
  const flush = () => {
    while (frames.length) frames.shift()(0)
  }
  const elapse = () => {
    for (const { callback } of timers.values()) callback()
    timers.clear()
    flush()
  }
  return { windowListeners, flush, elapse }
}

it('断线详情写进诊断 dataset 属性，重连后清掉', () => {
  class FakeElement {
    constructor(dataset = {}) {
      this.dataset = dataset
      this.hidden = true
      this.attributes = new Map()
      this.classList = { toggle() {} }
    }
    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
    hasAttribute(name) {
      return this.attributes.has(name)
    }
  }
  const docEl = new FakeElement()
  const offline = new FakeElement()
  globalThis.Element = FakeElement
  const { windowListeners, flush, elapse } = installOfflineHarness(docEl, offline)

  windowListeners.get('livecell:disconnected')({ detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts: 0 } })
  expect(docEl.dataset.kxedDisconnectReason, '离线延迟到期前不写入').toBe(undefined)

  elapse()
  expect(offline.hidden).toBe(false)
  expect(docEl.dataset.kxedDisconnectReason).toBe('handshake_failed')
  expect(docEl.dataset.kxedDisconnectCode).toBe('1006')
  expect(docEl.dataset.kxedDisconnectStage).toBe('connecting')
  expect(offline.dataset.kxedDisconnectReason).toBe('handshake_failed')
  expect(offline.dataset.kxedDisconnectCode).toBe('1006')
  expect(offline.dataset.kxedDisconnectStage).toBe('connecting')

  windowListeners.get('livecell:offline')({ detail: { attempts: 8, reason: 'exhausted', code: 1006, stage: 'connecting' } })
  flush()
  expect(docEl.dataset.kxedDisconnectReason).toBe('exhausted')
  expect(offline.dataset.kxedDisconnectReason).toBe('exhausted')

  windowListeners.get('livecell:connected')()
  flush()
  for (const el of [docEl, offline]) {
    expect(el.dataset.kxedDisconnectReason).toBe(undefined)
    expect(el.dataset.kxedDisconnectCode).toBe(undefined)
    expect(el.dataset.kxedDisconnectStage).toBe(undefined)
  }
})

it('离线提示补充文字追加在 .kxed-alert-body 里面，不在 .kxed-alert 里与它并排', () => {
  class FakeElement {
    constructor(className = '') {
      this.className = className
      this.dataset = {}
      this.hidden = true
      this.attributes = new Map()
      this.children = []
      this.classList = { toggle() {} }
    }
    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
    hasAttribute(name) {
      return this.attributes.has(name)
    }
    append(child) {
      this.children.push(child)
    }
    querySelector(selector) {
      if (selector === '.kxed-alert-body') return this.alertBody ?? null
      if (selector === '.kxed-alert') return this.alert ?? null
      if (selector === '.kxed-offline-scent') return (this.alertBody ?? this.alert ?? this).children.find((c) => c.className === 'kxed-offline-scent') ?? null
      return null
    }
  }
  globalThis.Element = FakeElement
  for (const host of ['alertBody', 'alert', 'root']) {
    const offline = new FakeElement('kxed-offline-notice')
    if (host !== 'root') offline.alert = new FakeElement('kxed-alert')
    if (host === 'alertBody') offline.alertBody = new FakeElement('kxed-alert-body')
    const { windowListeners, elapse } = installOfflineHarness(new FakeElement(), offline, () => new FakeElement())
    for (const attempts of [0, 1, 3]) {
      windowListeners.get('livecell:disconnected')({ detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts } })
      elapse()
      const target = offline[host] ?? offline
      expect(
        target.children.map((item) => item.className),
        host,
      ).toStrictEqual(['kxed-offline-scent'])
      if (offline.alertBody) expect(offline.alert.children.length).toBe(0)
    }
  }
})
