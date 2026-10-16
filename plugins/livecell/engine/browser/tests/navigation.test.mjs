import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { deferAlpine } from './support/alpine-boot.mjs'

test('navigation replaces the inner page and notifications without replaying stale work', async () => {
  const browser = fakeBrowser()
  new PageSession(new KxedHooks()).start()

  const socket = browser.socket()
  socket.emit('open')
  const connect = socket.sent[0]
  socket.respond(reply(connect, 'page-a-1', []))
  await browser.until(() => browser.connected === 1)

  browser.input.value = 'stale'
  browser.documentEvent('input', browser.input)
  const firstLink = browser.link
  browser.click(firstLink)
  browser.click(firstLink)
  assert.deepEqual(
    socket.sent.map((message) => message.kind),
    ['connect', 'navigate'],
  )

  await new Promise((resolve) => setTimeout(resolve, 8))
  const toB = socket.sent[1]
  socket.respond(reply(toB, 'page-b-1', [pageMorph(toB.page, 'page-b-1', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-1')

  browser.click(firstLink)
  assert.equal(socket.sent.length, 2)
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 1)
  browser.assertSinglePage('page-b-1')
  assert.equal(browser.notifications.html, '<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"></div>')
  assert.equal(socket.sent.length, 2)

  browser.click(browser.link)
  const toA = socket.sent[2]
  socket.respond(reply(toA, 'page-a-2', [pageMorph(toA.page, 'page-a-2', 'a'), notificationMorph('<span data-notification-id="fresh">fresh</span>'), { kind: 'navigate', url: '/a' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-a-2')
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 2)
  browser.assertSinglePage('page-a-2')
  assert.equal(browser.notifications.html.match(/data-notification-id/g)?.length, 1)

  const pushesBeforePopstate = browser.historyUrls.length
  browser.setLocation('/b')
  browser.windowEvent('popstate')
  const popToB = socket.sent[3]
  socket.respond(reply(popToB, 'page-b-2', [pageMorph(popToB.page, 'page-b-2', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-2')
  await browser.flushFrames()
  await browser.until(() => browser.notifications.morphCount === 3)

  browser.assertSinglePage('page-b-2')
  assert.equal(browser.historyUrls.length, pushesBeforePopstate)
  assert.equal(browser.notifications.html.includes('data-notification-id'), false)
  assert.equal(browser.notifications.morphCount, 3)
  assert.deepEqual(
    socket.sent.map((message) => message.kind),
    ['connect', 'navigate', 'navigate', 'navigate'],
  )
  assert.equal(
    socket.sent.some((message) => message.updates.length > 0),
    false,
  )
  assert.equal(browser.errors.length, 0)
})

function pageMorph(target, page, route) {
  return { kind: 'morph', target, html: `<div id="lc-${page}" data-livecell-id="${page}" data-route="${route}">${route}</div>` }
}

function notificationMorph(body) {
  return { kind: 'morph', target: 'livecell-notifications', html: `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications">${body}</div>` }
}

function reply(request, page, effects) {
  return { version: 1, page, connection: `connection-${page}`, csrf: `csrf-${page}`, event_id: request.event_id, revision: 0, returns: [], dispatches: [], assets: [], effects }
}

function fakeBrowser() {
  const documentListeners = new Map()
  const windowListeners = new Map()
  const elements = new Map()
  const frames = new Map()
  const historyUrls = []
  const errors = []
  let frameSequence = 0
  let connected = 0

  class FakeElement {
    constructor(id = '') {
      this.id = id
      this.dataset = {}
      this.isConnected = true
      this.parentElement = null
      this.attributes = new Map()
      this.html = ''
    }

    closest(selector) {
      let element = this
      while (element) {
        if (selector === '[data-livecell-page]' && element.dataset.livecellPage) return element
        if (selector === '[data-livecell-navigate]' && Object.hasOwn(element.dataset, 'livecellNavigate')) return element
        if (selector === '[data-livecell-model]' && element.dataset.livecellModel) return element
        if (selector === '[data-livecell-click]' && element.dataset.livecellClick) return element
        element = element.parentElement
      }
      return null
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }

    querySelectorAll() {
      return []
    }
  }

  class FakeInput extends FakeElement {
    constructor(parent) {
      super()
      this.parentElement = parent
      this.checked = false
      this.type = 'text'
      this.value = ''
      this.dataset = { livecellModel: 'name', livecellEvents: 'input', livecellDebounce: '5' }
    }
  }

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances = []

    constructor() {
      this.readyState = FakeWebSocket.OPEN
      this.listeners = new Map()
      this.sent = []
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }

    emit(name, payload = {}) {
      this.listeners.get(name)?.(payload)
    }

    respond(message) {
      this.emit('message', { data: JSON.stringify(message) })
    }

    send(payload) {
      this.sent.push(JSON.parse(payload))
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  const outer = new FakeElement()
  outer.dataset = { livecellEndpoint: '/_livecell', livecellConnection: 'connection-page-a-1', livecellPage: 'page-a-1', livecellCsrf: 'csrf-page-a-1', livecellRevision: '0' }
  const notifications = new FakeElement('lc-livecell-notifications')
  notifications.morphCount = 0
  elements.set(notifications.id, notifications)
  let inner = new FakeElement('lc-page-a-1')
  inner.parentElement = outer
  elements.set(inner.id, inner)
  let link
  let input

  function controls(route) {
    link = new FakeElement()
    link.parentElement = inner
    link.dataset.livecellNavigate = ''
    link.href = `http://example.test/${route === 'a' ? 'b' : 'a'}`
    link.download = ''
    link.target = ''
    input = new FakeInput(inner)
  }
  controls('a')

  class BrowserEvent {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }

  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.Element = FakeElement
  globalThis.HTMLElement = FakeElement
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.HTMLButtonElement = class {}
  globalThis.document = {
    activeElement: null,
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name, handler) => documentListeners.set(name, handler),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? outer : null),
    querySelectorAll: () => [],
    getElementById: (id) => elements.get(id) || null,
  }
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  const location = { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign() {} }
  const history = {
    pushState(_state, _title, url) {
      historyUrls.push(url)
      setLocation(url)
    },
  }
  globalThis.window = {
    Alpine: {
      magic() {},
      morph(target, html) {
        const id = html.match(/\bid="([^"]+)"/)?.[1]
        assert.ok(id)
        elements.delete(target.id)
        target.id = id
        target.html = html
        elements.set(id, target)
        if (target === notifications) {
          notifications.morphCount += 1
          return
        }
        assert.equal(target, inner)
        link.isConnected = false
        input.isConnected = false
        inner = target
        controls(html.match(/data-route="([^"]+)"/)?.[1])
      },
    },
    location,
    history,
    addEventListener: (name, handler) => windowListeners.set(name, handler),
    dispatchEvent(event) {
      if (event.type === 'livecell:connected') connected += 1
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  }
  globalThis.history = history
  globalThis.requestAnimationFrame = (callback) => {
    const id = ++frameSequence
    frames.set(id, callback)
    return id
  }
  globalThis.cancelAnimationFrame = (id) => frames.delete(id)
  globalThis.fetch = async () => {
    throw new Error('navigation unexpectedly used HTTP')
  }

  deferAlpine(globalThis.window, globalThis.document)

  function setLocation(url) {
    const target = new URL(url, location.href)
    location.href = target.href
    location.pathname = target.pathname
    location.search = target.search
  }

  return {
    outer,
    notifications,
    historyUrls,
    errors,
    get connected() {
      return connected
    },
    get link() {
      return link
    },
    get input() {
      return input
    },
    socket: () => FakeWebSocket.instances[0],
    setLocation,
    documentEvent(name, target) {
      documentListeners.get(name)?.({ target, type: name })
    },
    click(target) {
      documentListeners.get('click')?.({ target, type: 'click', button: 0, metaKey: false, ctrlKey: false, preventDefault() {} })
    },
    windowEvent(name) {
      windowListeners.get(name)?.({ type: name })
    },
    async flushFrames() {
      while (frames.size > 0) {
        const callbacks = [...frames.values()]
        frames.clear()
        for (const callback of callbacks) callback(0)
        await Promise.resolve()
      }
    },
    async until(predicate) {
      for (let attempt = 0; attempt < 50; attempt += 1) {
        if (predicate()) return
        await Promise.resolve()
      }
      assert.fail('condition was not reached')
    },
    assertSinglePage(page) {
      assert.equal(elements.get(`lc-${page}`), inner)
      assert.deepEqual(
        [...elements.keys()].filter((id) => id.startsWith('lc-page-')),
        [`lc-${page}`],
      )
      assert.equal(inner.parentElement, outer)
    },
  }
}
