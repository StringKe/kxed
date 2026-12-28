import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { COMMAND_TIMEOUT_MS, LivecellTimeoutError } from '../../src/client/command-deadline.ts'
import { KxedCommandError, LivecellDisconnectedError, LivecellRemountError } from '../../src/client/errors.ts'
import { FailureNotice, isUnanswered, WAITING_DELAY_MS } from '../../src/client/failure-notice.ts'
import { LivecellHttpError } from '../../src/transports/http.ts'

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

test('only commands the server never answered get the failure notice', () => {
  const event = command(null)
  for (const error of [new LivecellTimeoutError(), new LivecellDisconnectedError(), new LivecellHttpError(503), new LivecellHttpError(500)]) assert.equal(isUnanswered(event, error), true, error.message)
  const answered = [new LivecellHttpError(409), new LivecellHttpError(401), new LivecellHttpError(403), new LivecellHttpError(404, false, 'page_gone'), new KxedCommandError({ code: 'invalid', message: 'bad', operation_index: 0, target: 'save' }, [], 1), new Error('Livecell page changed')]
  for (const error of answered) assert.equal(isUnanswered(event, error), false, error.message)
  assert.equal(isUnanswered(command(null, 'query'), new LivecellTimeoutError()), false)
  assert.equal(isUnanswered(command(null, 'navigate'), new LivecellTimeoutError()), false)
})

test('a timed-out save shows a danger notice in the page stack with the nearest copy and retries under the same event id', () => {
  const { area, root, events, retried, notice, shown } = setup()
  const form = new FakeElement({ livecellCommandFailedTitle: 'Not saved', livecellCommandFailedRetry: 'Save again' })
  root.dataset.livecellCommandFailedMessage = 'Page message.'
  root.append(form)
  const save = new FakeElement()
  form.append(save)
  notice.show(command(save), new LivecellTimeoutError())

  assert.equal(events[0].type, 'livecell:command-failed')
  assert.equal(events[0].detail.target, 'save')
  const item = shown()
  assert.equal(area.children.length, 1, 'one stack in the notifications area')
  assert.equal(item.parent.className, 'kxed-notifications')
  assert.equal(item.id, 'lc-livecell-command-failed')
  assert.equal(item.attributes.get('role'), 'alert')
  assert.equal(item.attributes.get('data-level'), 'danger')
  assert.equal(item.attributes.has('data-livecell-runtime'), true)
  assert.equal(item.find('kxed-command-notice-title').textContent, 'Not saved', 'an ancestor overrides one item')
  assert.equal(item.find('kxed-command-notice-message').textContent, 'Page message.', 'other items come from the page root')
  assert.equal(item.find('kxed-close-button').attributes.get('aria-label'), 'Dismiss', 'items nobody wrote use the English default')
  const retry = item.find('kxed-command-notice-actions').children[0]
  assert.equal(retry.textContent, 'Save again')

  retry.listeners.get('click')()
  assert.equal(shown(), null)
  assert.equal(retried.length, 1)
  assert.equal(retried[0].resendEventId, 'e1')
  assert.equal(retried[0].loading, save)
  assert.deepEqual(retried[0].dispatch, command(save).dispatch)
  assert.equal('eventId' in retried[0] || 'outgoing' in retried[0] || 'timer' in retried[0], false)
})

test('a command failed by a remount is unanswered whether it was in flight or never sent', () => {
  const event = command(null)
  assert.equal(isUnanswered(event, new LivecellRemountError(true)), true)
  assert.equal(isUnanswered(event, new LivecellRemountError(false)), true)
  assert.equal(isUnanswered(command(null, 'navigate'), new LivecellRemountError(false)), false)
})

test('an in-flight command failed by a remount shows the unconfirmed-result notice and retries under the same event id', () => {
  const { retried, notice, shown } = setup()
  notice.show(command(null), new LivecellRemountError(true))
  const item = shown()
  assert.equal(item.find('kxed-command-notice-title').textContent, 'The action did not complete')
  item.find('kxed-command-notice-actions').children[0].listeners.get('click')()
  assert.equal(retried[0].resendEventId, 'e1')
})

test('a command rejected before it was sent during a remount shows the not-sent notice and retries as a new command', () => {
  const { retried, notice, shown } = setup()
  const { scope, target, payload, kind, loading, replace, operation, dispatch } = command(null)
  notice.show({ scope, target, payload, kind, loading, replace, operation, dispatch }, new LivecellRemountError(false))
  const item = shown()
  assert.equal(item.find('kxed-command-notice-title').textContent, 'The action was not sent')
  assert.equal(item.find('kxed-command-notice-actions').children[0].textContent, 'Retry')
  item.find('kxed-command-notice-actions').children[0].listeners.get('click')()
  assert.equal(retried.length, 1)
  assert.equal(retried[0].resendEventId, undefined)
})

test('the notice joins an existing stack and without any copy falls back to English', () => {
  const { area, notice, shown } = setup()
  const stack = new FakeElement()
  stack.className = 'kxed-notifications kxed-notification-stack'
  area.append(stack)
  notice.show(command(null), new LivecellHttpError(503))
  assert.equal(shown().parent, stack)
  assert.equal(shown().find('kxed-command-notice-title').textContent, 'The action did not complete')
  assert.equal(shown().find('kxed-command-notice-actions').children[0].textContent, 'Retry')
})

test('dismissing plays the leaving animation before the notice is removed', () => {
  const { notice, shown } = setup({ duration: '0.2s' })
  notice.show(command(null), new LivecellTimeoutError())
  const item = shown()
  item.find('kxed-close-button').listeners.get('click')()
  assert.equal(item.dataset.state, 'leaving')
  assert.equal(item.style.height, '48px', 'the collapse starts from the measured height')
  assert.ok(item.parent, 'kept until the animation ends')
  item.listeners.get('animationend')({ target: item })
  assert.equal(item.parent, null)
})

test('a command still unanswered after the first deadline shows a waiting status that its answer clears', () => {
  const { notice, shown, timers, elapse } = setup()
  const save = command(null)
  notice.sent(save)
  assert.ok(timers[0].ms > COMMAND_TIMEOUT_MS && timers[0].ms === WAITING_DELAY_MS, 'shown only after the first deadline has passed')
  elapse()
  const waiting = shown('kxed-command-waiting')
  assert.equal(waiting.id, 'lc-livecell-command-waiting')
  assert.equal(waiting.attributes.get('role'), 'status')
  assert.equal(waiting.find('kxed-command-notice-title').textContent, 'Still waiting for the server')
  notice.settled('other', 'e1')
  assert.equal(shown('kxed-command-waiting'), null)

  notice.sent(save)
  elapse()
  notice.show(save, new LivecellTimeoutError())
  assert.equal(shown('kxed-command-waiting'), null, 'the failure replaces the waiting status')
  assert.ok(shown())

  const answered = setup()
  answered.notice.sent(save)
  answered.notice.settled('save', 'e1')
  answered.elapse()
  assert.equal(answered.shown('kxed-command-waiting'), null, 'an answer before the deadline shows nothing')
})

test('a later answer for the same target, dismiss and a cancelled event all leave no notice', () => {
  const { notice, shown, area } = setup()
  notice.show(command(null), new LivecellTimeoutError())
  notice.show(command(null), new LivecellTimeoutError())
  assert.equal(area.children[0].children.length, 1, 'a second failure replaces the first notice')
  notice.settled('other', 'e2')
  assert.ok(shown())
  notice.settled('save', 'e2')
  assert.equal(shown(), null)

  notice.show(command(null), new LivecellTimeoutError())
  shown().find('kxed-close-button').listeners.get('click')()
  assert.equal(shown(), null)

  const cancelled = setup({ cancel: true })
  cancelled.notice.show(command(null), new LivecellTimeoutError())
  assert.equal(cancelled.shown(), null)
})

test('failure notice exposes x-request-id in custom event detail and rendered alert with localized label and copy button', async () => {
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
    assert.equal(events.length, 1)
    assert.equal(events[0].type, 'livecell:command-failed')
    assert.equal(events[0].detail.requestId, 'req-trace-42')
    const badge = shown().find('kxed-command-notice-request-id')
    assert.ok(badge)
    assert.equal(badge.attributes.get('data-request-id'), 'req-trace-42')
    assert.equal(badge.textContent, 'Request ID: req-trace-42')
    const copyBtn = badge.find('kxed-command-notice-copy')
    assert.ok(copyBtn, 'copy button is mounted next to request id')
    assert.equal(copyBtn.attributes.get('data-kxed-copy'), 'req-trace-42')
    assert.equal(copyBtn.textContent, 'Copy')

    copyBtn.listeners.get('click')({ stopPropagation() {} })
    await Promise.resolve()
    assert.deepEqual(copied, ['req-trace-42'])
    assert.equal(copyBtn.attributes.get('data-kxed-copied'), 'true')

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
      assert.equal(copyBtn.attributes.get('data-kxed-copied'), 'false')
      assert.match(result.textContent, /Select the text and copy it by hand/)
      assert.equal(badge.textContent, 'Request ID: req-trace-42')
    }
    navigator.clipboard = clipboard
    await copyBtn.listeners.get('click')({ stopPropagation() {} })
    assert.deepEqual(copied, ['req-trace-42', 'req-trace-42'])
    assert.equal(copyBtn.attributes.get('data-kxed-copied'), 'true')
    assert.equal(result.textContent, 'Copied')

    globalThis.document.documentElement = { lang: 'zh-CN' }
    notice.show(command(null), new LivecellHttpError(500, true, 'internal', 1000, 'req-zh-99'))
    const zhBadge = shown().find('kxed-command-notice-request-id')
    assert.equal(zhBadge.textContent, '请求编号：req-zh-99')
    const zhCopy = zhBadge.find('kxed-command-notice-copy')
    assert.equal(zhCopy.textContent, '复制')
    assert.equal(zhCopy.attributes.get('data-kxed-copy'), 'req-zh-99')
    assert.equal(zhCopy.attributes.get('data-kxed-copy-done'), '已复制')
  } finally {
    Object.defineProperty(globalThis, 'navigator', { value: prevNavigator, configurable: true })
  }
})
