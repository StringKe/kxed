import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { LivecellTimeoutError } from '../client/command-deadline.ts'
import { KxedCommandError, LivecellDisconnectedError } from '../client/errors.ts'
import { FailureNotice, isUnanswered } from '../client/failure-notice.ts'
import { LivecellHttpError } from '../transports/http.ts'

const COPY = '[data-livecell-failed-message]'

class FakeElement {
  constructor(dataset = {}) {
    this.dataset = dataset
    this.attributes = new Map()
    this.children = []
    this.parent = null
    this.listeners = new Map()
    this.className = ''
    this.textContent = ''
  }

  append(...children) {
    for (const child of children) child.parent = this
    this.children.push(...children)
  }

  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this)
    this.parent = null
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  setAttribute(name, value) {
    this.attributes.set(name, value)
  }

  closest(selector) {
    for (let element = this; element; element = element.parent) if (selector === COPY && element.dataset.livecellFailedMessage !== undefined) return element
    return null
  }

  querySelector(selector) {
    for (const child of this.children) {
      if (selector === COPY && child.dataset.livecellFailedMessage !== undefined) return child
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

function setup({ cancel = false } = {}) {
  const body = new FakeElement()
  const root = new FakeElement({ livecellPage: 'page-a' })
  const events = []
  globalThis.document = { body, createElement: () => new FakeElement(), querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null) }
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = { dispatchEvent: (event) => (events.push(event), !cancel) }
  const retried = []
  const notice = new FailureNotice((command) => retried.push(command))
  const shown = () => body.children[0]?.find('kxed-command-failed') ?? null
  return { body, root, events, retried, notice, shown }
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

test('a timed-out save shows a danger notice with the nearest copy and retries under the same event id', () => {
  const { body, root, events, retried, notice, shown } = setup()
  const form = new FakeElement({ livecellFailedTitle: 'Not saved', livecellFailedMessage: 'Try again.', livecellFailedRetry: 'Retry', livecellFailedDismiss: 'Dismiss' })
  root.append(form)
  const save = new FakeElement()
  form.append(save)
  notice.show(command(save), new LivecellTimeoutError())

  assert.equal(events[0].type, 'livecell:command-failed')
  assert.equal(events[0].detail.target, 'save')
  const item = shown()
  assert.equal(body.children[0].className, 'kxed-notifications')
  assert.equal(item.attributes.get('role'), 'alert')
  assert.equal(item.attributes.get('data-level'), 'danger')
  assert.equal(item.find('kxed-command-failed-title').textContent, 'Not saved')
  assert.equal(item.find('kxed-command-failed-message').textContent, 'Try again.')
  assert.equal(item.find('kxed-close-button').attributes.get('aria-label'), 'Dismiss')
  const retry = item.find('kxed-command-failed-actions').children[0]
  assert.equal(retry.textContent, 'Retry')

  retry.listeners.get('click')()
  assert.equal(shown(), null)
  assert.equal(retried.length, 1)
  assert.equal(retried[0].resendEventId, 'e1')
  assert.equal(retried[0].loading, save)
  assert.deepEqual(retried[0].dispatch, command(save).dispatch)
  assert.equal('eventId' in retried[0] || 'outgoing' in retried[0] || 'timer' in retried[0], false)
})

test('the notice falls back to copy inside the page, then to the built-in Chinese copy', () => {
  const inPage = setup()
  inPage.root.append(new FakeElement({ livecellFailedMessage: 'Page copy' }))
  inPage.notice.show(command(inPage.root), new LivecellDisconnectedError())
  assert.equal(inPage.shown().find('kxed-command-failed-message').textContent, 'Page copy')

  const bare = setup()
  bare.notice.show(command(null), new LivecellHttpError(503))
  assert.equal(bare.shown().find('kxed-command-failed-title').textContent, '操作没有完成')
  assert.equal(bare.shown().find('kxed-command-failed-actions').children[0].textContent, '重试')
})

test('a later answer for the same target, dismiss and a cancelled event all leave no notice', () => {
  const { notice, shown, body } = setup()
  notice.show(command(null), new LivecellTimeoutError())
  notice.show(command(null), new LivecellTimeoutError())
  assert.equal(body.children.length, 1, 'a second failure replaces the first notice')
  notice.settled('other')
  assert.ok(shown())
  notice.settled('save')
  assert.equal(shown(), null)

  notice.show(command(null), new LivecellTimeoutError())
  shown().find('kxed-close-button').listeners.get('click')()
  assert.equal(shown(), null)

  const cancelled = setup({ cancel: true })
  cancelled.notice.show(command(null), new LivecellTimeoutError())
  assert.equal(cancelled.body.children.length, 0)
})
