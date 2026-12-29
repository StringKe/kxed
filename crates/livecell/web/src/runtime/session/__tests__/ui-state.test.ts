import { expect, it, vi } from 'vite-plus/test'
import { KxedUiState, OFFLINE_DELAY_MS } from '../ui-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { FIELD, guardedPage, type GuardedElement } from './guarded-page'
import { installOfflineHarness } from './offline-harness'

type Dataset = Record<string, string | undefined>

const found = (root: GuardedElement | null, className: string) => defined(defined(root, '弹窗').find(className), className)
const fire = (node: GuardedElement | null, name: string, event?: object) => defined(defined(node, '节点').listeners.get(name), `${name} 监听`)(event)
const press = (root: GuardedElement | null, className: string) => fire(found(root, className), 'click')
const listener = (listeners: Map<string, (event?: object) => void>, name: string) => defined(listeners.get(name), `${name} 监听`)

it('UI 状态把 DOM 写入合并到动画帧里', () => {
  const documentListeners = new Map<string, (event?: object) => void>()
  const windowListeners = new Map<string, (event?: object) => void>()
  const frames: FrameRequestCallback[] = []
  const paint = () => defined(frames.shift(), '动画帧')(0)

  class FakeElement {
    dataset: Dataset
    hidden = false
    attributes = new Map<string, string>()
    classes = new Set<string>()
    classList = { toggle: (name: string, active: boolean) => (active ? this.classes.add(name) : this.classes.delete(name)) }

    constructor(dataset: Dataset = {}) {
      this.dataset = dataset
    }

    closest(selector: string) {
      return selector === FIELD && this.dataset.livecellModel ? this : null
    }

    setAttribute(name: string, value: string) {
      this.attributes.set(name, value)
    }
  }

  const loading = new FakeElement({ livecellTarget: 'save', livecellClass: 'active' })
  const dirty = new FakeElement({ livecellTarget: 'name' })
  const offline = new FakeElement()
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown
      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', {
    addEventListener(name: string, handler: (event?: object) => void) {
      documentListeners.set(name, handler)
    },
    querySelectorAll(selector: string) {
      if (selector === '[data-livecell-loading]') return [loading]
      if (selector === '[data-livecell-dirty]') return [dirty]
      if (selector === '[data-livecell-offline]') return [offline]
      return []
    },
    querySelector() {
      return null
    },
  })
  const timers = new Map<number, { callback: () => void; ms: number }>()
  vi.stubGlobal('window', {
    Alpine: { morph() {}, magic() {} },
    location: { href: 'http://localhost/' },
    addEventListener(name: string, handler: (event?: object) => void) {
      windowListeners.set(name, handler)
    },
    dispatchEvent() {
      return true
    },
    setTimeout(callback: () => void, ms: number) {
      timers.set(timers.size + 1, { callback, ms })
      return timers.size
    },
    clearTimeout(id: number) {
      timers.delete(id)
    },
  })
  const elapse = () => {
    const due = [...timers.values()]
    timers.clear()
    for (const { callback } of due) callback()
  }
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    frames.push(callback)
    return frames.length
  })
  vi.stubGlobal('cancelAnimationFrame', () => {})

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const emitHook = (name: string, detail: object) => hooks.emit(name, detail)
  const input = (model: string) => listener(documentListeners, 'input')({ target: new FakeElement({ livecellModel: model }) })

  emitHook('message.sent', { event_id: 'one', target: 'save' })
  emitHook('message.sent', { event_id: 'two', target: 'save' })
  expect(frames.length).toBe(1)
  paint()
  expect(loading.hidden).toBe(false)
  expect(loading.classes.has('active')).toBe(true)
  expect(offline.hidden, '首次握手之前页面不算离线').toBe(true)

  input('field:name')
  expect(frames.length).toBe(1)
  paint()
  expect(dirty.hidden).toBe(false)

  // Repeated inputs on an already-dirty field must not schedule redundant animation frames.
  input('field:name')
  listener(documentListeners, 'change')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  expect(frames.length).toBe(0)

  // Input on a distinct field schedules a frame.
  input('field:email')
  expect(frames.length).toBe(1)
  paint()

  emitHook('message.received', { event_id: 'one' })
  emitHook('message.received', { event_id: 'two' })
  expect(frames.length).toBe(1)
  paint()
  expect(loading.hidden).toBe(true)

  listener(windowListeners, 'livecell:disconnected')()
  expect(frames.length, '短于延迟的断线不改变任何东西').toBe(0)
  listener(windowListeners, 'livecell:connected')()
  paint()
  elapse()
  expect(offline.hidden).toBe(true)

  listener(windowListeners, 'livecell:disconnected')()
  expect([...timers.values()].map(({ ms }) => ms)).toStrictEqual([OFFLINE_DELAY_MS])
  elapse()
  paint()
  expect(offline.hidden).toBe(false)
  listener(windowListeners, 'livecell:connected')()
  paint()
  expect(offline.hidden).toBe(true)
})

it('声明了离开守卫时，只在输入未保存期间注册 beforeunload', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  listener(documentListeners, 'input')({ target: field(null) })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  page.guard = new FakeElement({ livecellConfirmLeave: '' })
  listener(documentListeners, 'input')({ target: field(page.guard) })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(true)

  hooks.emit('message.sent', { event_id: 'one', target: 'field:title' })
  hooks.emit('message.received', { event_id: 'one' })
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  page.guard.setAttribute('data-kxed-unsaved', '')
  listener(windowListeners, 'livecell:connected')()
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
  listener(documentListeners, 'input')({ target: field(page.guard, { livecellBind: 'field:amount' }) })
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
const UNANSWERED: [string, Record<string, string>, { event_id: string; target: string; updates: { path: string; value: string }[] }][] = [
  ['批次携带的非 live 字段', { livecellBind: 'field:amount' }, { event_id: 'save', target: 'save', updates: [{ path: 'field:amount', value: '7' }] }],
  ['live 字段更新', { livecellModel: 'field:title' }, { event_id: 'save', target: 'field:title', updates: [{ path: 'field:title', value: 'Desk' }] }],
]
for (const [kind, dataset, outgoing] of UNANSWERED) {
  it(`${kind}失败时保留离开守卫，直到同一路径的后续批次收到应答`, () => {
    const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click } = guardedPage()
    page.guard = new FakeElement({ livecellConfirmLeave: '' })
    listener(documentListeners, 'input')({ target: field(page.guard, dataset) })
    hooks.emit('message.sent', outgoing)
    hooks.emit('message.failed', { eventId: 'save', target: outgoing.target, error: new Error('Livecell command timed out') })
    flush()
    expect(windowListeners.has('beforeunload')).toBe(true)
    const link = new FakeElement()
    link.href = 'http://localhost/notes'
    expect(click(link).defaultPrevented).toBe(true)
    expect(page.body.children.find((child) => child.id === 'lc-livecell-leave')).toBeTruthy()
    press(defined(page.body.children[0], '离开弹窗'), 'kxed-color-primary')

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
  listener(documentListeners, 'input')({ target: field(page.guard) })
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
  expect([root?.tagName, root?.attributes.get('role')]).toStrictEqual(['DIALOG', 'alertdialog'])
  const named = (part: string, attribute: string) => (root?.attributes.get(attribute) === found(root, part).id ? found(root, part).textContent : null)
  expect(named('kxed-modal-heading', 'aria-labelledby')).toBe('Unsaved changes')
  expect(named('kxed-modal-description', 'aria-describedby')).toBe('Your changes will be lost.')
  const footer = found(root, 'kxed-modal-footer')
  expect(footer.children.map((button) => [button.textContent, button.className])).toStrictEqual([
    ['Leave', 'kxed-button kxed-button-default'],
    ['Stay', 'kxed-button kxed-color-primary'],
  ])
  expect(document.activeElement).toBe(footer.children[1])
  expect(page.root.attributes.has('inert')).toBe(true)

  click(link)
  expect(page.body.children.length).toBe(1)
})

it('点留下、按 Escape 或点遮罩时关闭弹窗，页面继续受守卫保护', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  const dismissals = [(root: GuardedElement | null) => press(root, 'kxed-color-primary'), (root: GuardedElement | null) => fire(root, 'cancel', { preventDefault() {} }), (root: GuardedElement | null) => press(root, 'kxed-modal-backdrop')]
  for (const dismiss of dismissals) {
    expect(click(link).defaultPrevented).toBe(true)
    dismiss(dialog())
    expect(dialog()).toBe(null)
    expect(page.root.attributes.has('inert')).toBe(false)
    expect(document.activeElement).toBe(link)
    expect(windowListeners.has('beforeunload')).toBe(true)
  }
  expect(page.followed).toStrictEqual([])
})

it('Tab 与 Shift+Tab 在关闭按钮和弹窗按钮之间正反两个方向循环', () => {
  const { click, link, dialog } = unsavedForm()
  click(link)
  const root = dialog()
  const close = found(root, 'kxed-modal-close')
  const [leave, stay] = found(root, 'kxed-modal-footer').children
  const tab = { key: 'Tab', shiftKey: false, defaultPrevented: false, preventDefault: () => (tab.defaultPrevented = true) }
  fire(root, 'keydown', tab)
  expect(tab.defaultPrevented).toBe(true)
  expect(document.activeElement).toBe(close)
  fire(root, 'keydown', tab)
  expect(document.activeElement).toBe(leave)
  fire(root, 'keydown', tab)
  expect(document.activeElement).toBe(stay)
  const back = { key: 'Tab', shiftKey: true, defaultPrevented: false, preventDefault: () => (back.defaultPrevented = true) }
  fire(root, 'keydown', back)
  expect(document.activeElement).toBe(leave)
  fire(root, 'keydown', back)
  expect(document.activeElement).toBe(close)
  fire(root, 'keydown', back)
  expect(document.activeElement).toBe(stay)
})

it('关闭按钮像 Escape 一样关掉离开弹窗，页面继续受守卫保护', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  click(link)
  press(dialog(), 'kxed-modal-close')
  expect(dialog()).toBe(null)
  expect(document.activeElement).toBe(link)
  expect(windowListeners.has('beforeunload')).toBe(true)
  expect(page.followed).toStrictEqual([])
})

it('选择离开时绕过守卫重放链接点击，并撤掉 beforeunload', () => {
  const { windowListeners, page, flush, click, link, dialog } = unsavedForm()
  click(link)
  press(dialog(), 'kxed-button-default')
  expect(dialog()).toBe(null)
  expect(page.followed.length).toBe(1)
  expect(page.followed[0]?.defaultPrevented).toBe(false)
  expect(windowListeners.has('beforeunload')).toBe(false)
  flush()
  expect(windowListeners.has('beforeunload')).toBe(false)

  const detached = unsavedForm()
  detached.click(detached.link)
  detached.link.isConnected = false
  press(detached.dialog(), 'kxed-button-default')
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
  press(dialog(), 'kxed-color-primary')
  expect(dialog()).toBe(null)

  const shiftEntered = keydown(sortLink, { key: 'Enter', shiftKey: true })
  expect(shiftEntered.defaultPrevented).toBe(true)
  expect(shiftEntered.stopped).toBe(true)
  expect(dialog()).toBeTruthy()
  press(dialog(), 'kxed-button-default')
  expect(dialog()).toBe(null)
  expect(page.assigned).toStrictEqual(['http://localhost/notes?sort=created_at:desc,title:asc'])
})

it('离开弹窗按弹窗的阶段类名进出场，淡出结束后移除', async () => {
  const { page, click, link, dialog } = unsavedForm()
  const { promise: finished, resolve: fade } = Promise.withResolvers<void>()
  const { promise: cancelled, reject: cancel } = Promise.withResolvers<void>()
  page.animations = [{ finished }, { finished: cancelled }]
  click(link)
  const root = dialog()
  expect(root?.className).toBe('kxed-modal kxed-modal-enter')
  press(root, 'kxed-color-primary')
  expect(root?.className).toBe('kxed-modal kxed-modal-leave kxed-modal-hidden')
  expect(root?.inert).toBe(true)
  expect(page.root.attributes.has('inert')).toBe(false)
  expect(document.activeElement, '弹窗消失之前，它背后的页面拿不到焦点').not.toBe(link)
  cancel(new Error('cancelled'))
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(dialog(), '单是过渡被取消不会结束淡出').toBe(root)
  fade()
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(dialog()).toBe(null)
  expect(document.activeElement).toBe(link)

  click(link)
  press(dialog(), 'kxed-color-primary')
  click(link)
  expect(page.body.children.length, '重新打开时丢掉还在淡出的那一份').toBe(1)
  await new Promise((resolve) => setTimeout(resolve, 0))
  expect(document.activeElement, '被丢掉的那一份不会把焦点从新弹窗里拉走').toBe(found(dialog(), 'kxed-color-primary'))
})

it('断线详情写进诊断 dataset 属性，重连后清掉', () => {
  class FakeElement {
    dataset: Dataset
    hidden = true
    attributes = new Map<string, string>()
    classList = { toggle() {} }

    constructor(dataset: Dataset = {}) {
      this.dataset = dataset
    }
    setAttribute(name: string, value: string) {
      this.attributes.set(name, value)
    }
    hasAttribute(name: string) {
      return this.attributes.has(name)
    }
  }
  const docEl = new FakeElement()
  const offline = new FakeElement()
  vi.stubGlobal('Element', FakeElement)
  const { fire: emit, flush, elapse } = installOfflineHarness(docEl, offline)

  emit('livecell:disconnected', { detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts: 0 } })
  expect(docEl.dataset.kxedDisconnectReason, '离线延迟到期前不写入').toBe(undefined)

  elapse()
  expect(offline.hidden).toBe(false)
  expect(docEl.dataset.kxedDisconnectReason).toBe('handshake_failed')
  expect(docEl.dataset.kxedDisconnectCode).toBe('1006')
  expect(docEl.dataset.kxedDisconnectStage).toBe('connecting')
  expect(offline.dataset.kxedDisconnectReason).toBe('handshake_failed')
  expect(offline.dataset.kxedDisconnectCode).toBe('1006')
  expect(offline.dataset.kxedDisconnectStage).toBe('connecting')

  emit('livecell:offline', { detail: { attempts: 8, reason: 'exhausted', code: 1006, stage: 'connecting' } })
  flush()
  expect(docEl.dataset.kxedDisconnectReason).toBe('exhausted')
  expect(offline.dataset.kxedDisconnectReason).toBe('exhausted')

  emit('livecell:connected')
  flush()
  for (const el of [docEl, offline]) {
    expect(el.dataset.kxedDisconnectReason).toBe(undefined)
    expect(el.dataset.kxedDisconnectCode).toBe(undefined)
    expect(el.dataset.kxedDisconnectStage).toBe(undefined)
  }
})

it('离线提示补充文字追加在 .kxed-alert-body 里面，不在 .kxed-alert 里与它并排', () => {
  class FakeElement {
    className: string
    dataset = {}
    hidden = true
    attributes = new Map<string, string>()
    children: FakeElement[] = []
    classList = { toggle() {} }
    declare alert?: FakeElement
    declare alertBody?: FakeElement

    constructor(className = '') {
      this.className = className
    }
    setAttribute(name: string, value: string) {
      this.attributes.set(name, value)
    }
    hasAttribute(name: string) {
      return this.attributes.has(name)
    }
    append(child: FakeElement) {
      this.children.push(child)
    }
    querySelector(selector: string) {
      if (selector === '.kxed-alert-body') return this.alertBody ?? null
      if (selector === '.kxed-alert') return this.alert ?? null
      if (selector === '.kxed-offline-scent') return (this.alertBody ?? this.alert ?? this).children.find((c) => c.className === 'kxed-offline-scent') ?? null
      return null
    }
  }
  vi.stubGlobal('Element', FakeElement)
  for (const host of ['alertBody', 'alert', 'root'] as const) {
    const offline = new FakeElement('kxed-offline-notice')
    if (host !== 'root') offline.alert = new FakeElement('kxed-alert')
    if (host === 'alertBody') offline.alertBody = new FakeElement('kxed-alert-body')
    const { fire: emit, elapse } = installOfflineHarness(new FakeElement(), offline, () => new FakeElement())
    for (const attempts of [0, 1, 3]) {
      emit('livecell:disconnected', { detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts } })
      elapse()
      const target = host === 'root' ? offline : defined(offline[host], host)
      expect(
        target.children.map((item) => item.className),
        host,
      ).toStrictEqual(['kxed-offline-scent'])
      if (offline.alertBody) expect(offline.alert?.children.length).toBe(0)
    }
  }
})
