import assert from 'node:assert/strict'
import { deferAlpine } from '#tests/alpine-boot'

export function fakeBrowser() {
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

    getAttribute(name) {
      return this.attributes.get(name) ?? null
    }

    addEventListener() {}

    removeEventListener() {}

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
  outer.dataset = { livecellEndpoint: '/_livecell', livecellConnection: 'connection-page-a-1', livecellPage: 'page-a-1', livecellCsrf: 'csrf-page-a-1', livecellRevision: '0', livecellCommandTransport: 'websocket' }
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
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target, html) {
        const id = html.match(/\bid="([^"]+)"/)?.[1]
        assert.ok(id)
        elements.delete(target.id)
        target.id = id
        target.html = html
        elements.set(id, target)
        if (target === notifications) {
          notifications.morphCount += 1
          return target
        }
        assert.equal(target, inner)
        link.isConnected = false
        input.isConnected = false
        inner = target
        controls(html.match(/data-route="([^"]+)"/)?.[1])
        return target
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
