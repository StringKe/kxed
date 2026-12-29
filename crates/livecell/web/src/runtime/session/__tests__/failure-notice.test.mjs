import { expect, it } from 'vite-plus/test'
import { COMMAND_TIMEOUT_MS, LivecellTimeoutError } from '#runtime/transport/command-deadline'
import { KxedCommandError, LivecellDisconnectedError, LivecellRemountError } from '#runtime/protocol/errors'
import { FailureNotice, isUnanswered, WAITING_DELAY_MS } from '../failure-notice'
import { LivecellHttpError } from '#runtime/transport/http'

const dataKey = (attribute) => attribute.slice(5).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())

// 只实现提示用到的 DOM 面：父子关系、dataset、按 data 属性与 class 的查询、事件监听与动画时长。
class FakeElement {
  constructor(dataset = {}) {
    this.dataset = dataset
    this.attributes = new Map()
    this.children = []
    this.parent = null
    this.listeners = new Map()
    this.className = ''
    this.textContent = ''
    this.style = {}
    this.offsetHeight = 48
  }

  get id() {
    return this.attributes.get('id') ?? this._id ?? ''
  }

  set id(value) {
    this._id = value
  }

  append(...children) {
    for (const child of children) {
      child.remove()
      child.parent = this
    }
    this.children.push(...children)
  }

  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this)
    this.parent = null
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  removeEventListener(name, handler) {
    if (this.listeners.get(name) === handler) this.listeners.delete(name)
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

  closest(selector) {
    const key = dataKey(selector.slice(1, -1))
    for (let element = this; element; element = element.parent) if (element.dataset[key] !== undefined) return element
    return null
  }

  querySelector(selector) {
    for (const child of this.children) {
      if (selector === '.kxed-notifications' && String(child.className).split(' ').includes('kxed-notifications')) return child
      const nested = child.querySelector(selector)
      if (nested) return nested
    }
    return null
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

function setup({ cancel = false, duration = '0s' } = {}) {
  const body = new FakeElement()
  const root = new FakeElement({ livecellPage: 'page-a' })
  const area = new FakeElement()
  body.append(root, area)
  const events = []
  const timers = []
  globalThis.document = {
    body,
    createElement: () => new FakeElement(),
    getElementById: (id) => (id === 'lc-livecell-notifications' ? area : null),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
  }
  globalThis.getComputedStyle = () => ({ animationDuration: duration })
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    dispatchEvent: (event) => (events.push(event), !cancel),
    setTimeout: (callback, ms) => timers.push({ callback, ms }),
    clearTimeout: (id) => timers[id - 1] && (timers[id - 1].cleared = true),
  }
  const retried = []
  const notice = new FailureNotice((command) => retried.push(command))
  const shown = (className = 'kxed-command-failed') => area.find(className)
  const elapse = () => timers.filter((timer) => !timer.cleared).forEach((timer) => ((timer.cleared = true), timer.callback()))
  return { body, root, area, events, timers, retried, notice, shown, elapse }
}

function command(loading, kind = 'event') {
  const dispatch = { kind: 'event', transport: 'auto', updates: [{ path: 'field:amount', value: '7' }], calls: [{ method: 'save', params: [], metadata: {} }] }
  return { scope: 'page-a', target: 'save', payload: {}, kind, loading, replace: false, operation: 'batch', dispatch, eventId: 'e1', outgoing: {}, timer: 0, replayCount: 1, transport: 'http', sentAt: 0, busyRetries: 0 }
}

it('只有服务端从未答复的命令才显示失败提示', () => {
  const event = command(null)
  for (const error of [new LivecellTimeoutError(), new LivecellDisconnectedError(), new LivecellHttpError(503), new LivecellHttpError(500)]) expect(isUnanswered(event, error), error.message).toBe(true)
  const answered = [new LivecellHttpError(409), new LivecellHttpError(401), new LivecellHttpError(403), new LivecellHttpError(404, false, 'page_gone'), new KxedCommandError({ code: 'invalid', message: 'bad', operation_index: 0, target: 'save' }, [], 1), new Error('Livecell page changed')]
  for (const error of answered) expect(isUnanswered(event, error), error.message).toBe(false)
  expect(isUnanswered(command(null, 'query'), new LivecellTimeoutError())).toBe(false)
  expect(isUnanswered(command(null, 'navigate'), new LivecellTimeoutError())).toBe(false)
})

it('保存超时时在页面通知栈里显示危险提示，文案就近取，重试沿用同一个 event id', () => {
  const { area, root, events, retried, notice, shown } = setup()
  const form = new FakeElement({ livecellCommandFailedTitle: 'Not saved', livecellCommandFailedRetry: 'Save again' })
  root.dataset.livecellCommandFailedMessage = 'Page message.'
  root.append(form)
  const save = new FakeElement()
  form.append(save)
  notice.show(command(save), new LivecellTimeoutError())

  expect(events[0].type).toBe('livecell:command-failed')
  expect(events[0].detail.target).toBe('save')
  const item = shown()
  expect(area.children.length, '通知区域里只有一个通知栈').toBe(1)
  expect(item.parent.className).toBe('kxed-notifications')
  expect(item.id).toBe('lc-livecell-command-failed')
  expect(item.attributes.get('role')).toBe('alert')
  expect(item.attributes.get('data-level')).toBe('danger')
  expect(item.attributes.has('data-livecell-runtime')).toBe(true)
  expect(item.find('kxed-command-notice-title').textContent, '祖先元素覆盖单项文案').toBe('Not saved')
  expect(item.find('kxed-command-notice-message').textContent, '其余项取自页面根节点').toBe('Page message.')
  expect(item.find('kxed-close-button').attributes.get('aria-label'), '没人写的项用英文默认值').toBe('Dismiss')
  const retry = item.find('kxed-command-notice-actions').children[0]
  expect(retry.textContent).toBe('Save again')

  retry.listeners.get('click')()
  expect(shown()).toBe(null)
  expect(retried.length).toBe(1)
  expect(retried[0].resendEventId).toBe('e1')
  expect(retried[0].loading).toBe(save)
  expect(retried[0].dispatch).toStrictEqual(command(save).dispatch)
  expect('eventId' in retried[0] || 'outgoing' in retried[0] || 'timer' in retried[0]).toBe(false)
})

it('因重挂载而失败的命令无论在途还是未发出都算未答复', () => {
  const event = command(null)
  expect(isUnanswered(event, new LivecellRemountError(true))).toBe(true)
  expect(isUnanswered(event, new LivecellRemountError(false))).toBe(true)
  expect(isUnanswered(command(null, 'navigate'), new LivecellRemountError(false))).toBe(false)
})

it('在途命令因重挂载失败时提示结果未确认，重试沿用同一个 event id', () => {
  const { retried, notice, shown } = setup()
  notice.show(command(null), new LivecellRemountError(true))
  const item = shown()
  expect(item.find('kxed-command-notice-title').textContent).toBe('The action did not complete')
  item.find('kxed-command-notice-actions').children[0].listeners.get('click')()
  expect(retried[0].resendEventId).toBe('e1')
})

it('重挂载期间发出前就被拒绝的命令提示未发送，重试按新命令处理', () => {
  const { retried, notice, shown } = setup()
  const { scope, target, payload, kind, loading, replace, operation, dispatch } = command(null)
  notice.show({ scope, target, payload, kind, loading, replace, operation, dispatch }, new LivecellRemountError(false))
  const item = shown()
  expect(item.find('kxed-command-notice-title').textContent).toBe('The action was not sent')
  expect(item.find('kxed-command-notice-actions').children[0].textContent).toBe('Retry')
  item.find('kxed-command-notice-actions').children[0].listeners.get('click')()
  expect(retried.length).toBe(1)
  expect(retried[0].resendEventId).toBe(undefined)
})

it('提示并入已有的通知栈，没有任何文案时退回英文', () => {
  const { area, notice, shown } = setup()
  const stack = new FakeElement()
  stack.className = 'kxed-notifications kxed-notification-stack'
  area.append(stack)
  notice.show(command(null), new LivecellHttpError(503))
  expect(shown().parent).toBe(stack)
  expect(shown().find('kxed-command-notice-title').textContent).toBe('The action did not complete')
  expect(shown().find('kxed-command-notice-actions').children[0].textContent).toBe('Retry')
})

it('关闭提示时先播放离场动画再移除', () => {
  const { notice, shown } = setup({ duration: '0.2s' })
  notice.show(command(null), new LivecellTimeoutError())
  const item = shown()
  item.find('kxed-close-button').listeners.get('click')()
  expect(item.dataset.state).toBe('leaving')
  expect(item.style.height, '收起从量出的高度开始').toBe('48px')
  expect(item.parent, '动画结束前保留').toBeTruthy()
  item.listeners.get('animationend')({ target: item })
  expect(item.parent).toBe(null)
})

it('首个期限过后仍未答复的命令显示等待状态，答复到达后清除', () => {
  const { notice, shown, timers, elapse } = setup()
  const save = command(null)
  notice.sent(save)
  expect(timers[0].ms > COMMAND_TIMEOUT_MS && timers[0].ms === WAITING_DELAY_MS, '首个期限过后才显示').toBeTruthy()
  elapse()
  const waiting = shown('kxed-command-waiting')
  expect(waiting.id).toBe('lc-livecell-command-waiting')
  expect(waiting.attributes.get('role')).toBe('status')
  expect(waiting.find('kxed-command-notice-title').textContent).toBe('Still waiting for the server')
  notice.settled('other', 'e1')
  expect(shown('kxed-command-waiting')).toBe(null)

  notice.sent(save)
  elapse()
  notice.show(save, new LivecellTimeoutError())
  expect(shown('kxed-command-waiting'), '失败提示替换等待状态').toBe(null)
  expect(shown()).toBeTruthy()

  const answered = setup()
  answered.notice.sent(save)
  answered.notice.settled('save', 'e1')
  answered.elapse()
  expect(answered.shown('kxed-command-waiting'), '期限前就答复时什么都不显示').toBe(null)
})

it('同一目标之后得到答复、手动关闭、事件被取消时都不留提示', () => {
  const { notice, shown, area } = setup()
  notice.show(command(null), new LivecellTimeoutError())
  notice.show(command(null), new LivecellTimeoutError())
  expect(area.children[0].children.length, '第二次失败替换第一条提示').toBe(1)
  notice.settled('other', 'e2')
  expect(shown()).toBeTruthy()
  notice.settled('save', 'e2')
  expect(shown()).toBe(null)

  notice.show(command(null), new LivecellTimeoutError())
  shown().find('kxed-close-button').listeners.get('click')()
  expect(shown()).toBe(null)

  const cancelled = setup({ cancel: true })
  cancelled.notice.show(command(null), new LivecellTimeoutError())
  expect(cancelled.shown()).toBe(null)
})

it('失败提示在事件 detail 与提示内容里给出 x-request-id，带本地化标签与复制按钮', async () => {
  const { notice, events, shown } = setup()
  const copied = []
  const prevNavigator = globalThis.navigator
  Object.defineProperty(globalThis, 'navigator', {
    value: { clipboard: { writeText: (value) => (copied.push(value), Promise.resolve()) } },
    configurable: true,
  })
  try {
    globalThis.document.documentElement = { lang: 'en' }
    notice.show(command(null), new LivecellHttpError(503, true, 'unavailable', 1000, 'req-trace-42'))
    expect(events.length).toBe(1)
    expect(events[0].type).toBe('livecell:command-failed')
    expect(events[0].detail.requestId).toBe('req-trace-42')
    const badge = shown().find('kxed-command-notice-request-id')
    expect(badge).toBeTruthy()
    expect(badge.attributes.get('data-request-id')).toBe('req-trace-42')
    expect(badge.textContent).toBe('Request ID: req-trace-42')
    const copyBtn = badge.find('kxed-command-notice-copy')
    expect(copyBtn, '复制按钮挂在请求编号旁').toBeTruthy()
    expect(copyBtn.attributes.get('data-kxed-copy')).toBe('req-trace-42')
    expect(copyBtn.textContent).toBe('Copy')

    copyBtn.listeners.get('click')({ stopPropagation() {} })
    await Promise.resolve()
    expect(copied).toStrictEqual(['req-trace-42'])
    expect(copyBtn.attributes.get('data-kxed-copied')).toBe('true')

    const result = badge.find('kxed-command-notice-copy-result')
    const clipboard = navigator.clipboard
    for (const unavailable of [
      undefined,
      {},
      {
        writeText: async () => {
          throw new DOMException('denied', 'NotAllowedError')
        },
      },
    ]) {
      navigator.clipboard = unavailable
      await copyBtn.listeners.get('click')({ stopPropagation() {} })
      expect(copyBtn.attributes.get('data-kxed-copied')).toBe('false')
      expect(result.textContent).toMatch(/Select the text and copy it by hand/)
      expect(badge.textContent).toBe('Request ID: req-trace-42')
    }
    navigator.clipboard = clipboard
    await copyBtn.listeners.get('click')({ stopPropagation() {} })
    expect(copied).toStrictEqual(['req-trace-42', 'req-trace-42'])
    expect(copyBtn.attributes.get('data-kxed-copied')).toBe('true')
    expect(result.textContent).toBe('Copied')

    globalThis.document.documentElement = { lang: 'zh-CN' }
    notice.show(command(null), new LivecellHttpError(500, true, 'internal', 1000, 'req-zh-99'))
    const zhBadge = shown().find('kxed-command-notice-request-id')
    expect(zhBadge.textContent).toBe('请求编号：req-zh-99')
    const zhCopy = zhBadge.find('kxed-command-notice-copy')
    expect(zhCopy.textContent).toBe('复制')
    expect(zhCopy.attributes.get('data-kxed-copy')).toBe('req-zh-99')
    expect(zhCopy.attributes.get('data-kxed-copy-done')).toBe('已复制')
  } finally {
    Object.defineProperty(globalThis, 'navigator', { value: prevNavigator, configurable: true })
  }
})
