import { expect, vi } from 'vite-plus/test'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'
import type { WireMessage } from '#runtime/protocol/index'

export function fakeBrowser() {
  const documentListeners = new Map<string, (event: object) => void>()
  const windowListeners = new Map<string, (event: object) => void>()
  const elements = new Map<string, FakeElement>()
  const frames = new Map<number, FrameRequestCallback>()
  const historyUrls: string[] = []
  const errors: unknown[] = []
  let frameSequence = 0
  let connected = 0

  class FakeElement {
    id: string
    dataset: Record<string, string | undefined> = {}
    isConnected = true
    parentElement: FakeElement | null = null
    attributes = new Map<string, string>()
    html = ''
    morphCount = 0
    declare href?: string
    declare download?: string
    declare target?: string

    constructor(id = '') {
      this.id = id
    }

    closest(selector: string) {
      let element: FakeElement | null = this
      while (element) {
        if (selector === '[data-livecell-page]' && element.dataset.livecellPage) return element
        if (selector === '[data-livecell-navigate]' && Object.hasOwn(element.dataset, 'livecellNavigate')) return element
        if (selector === '[data-livecell-model]' && element.dataset.livecellModel) return element
        if (selector === '[data-livecell-click]' && element.dataset.livecellClick) return element
        element = element.parentElement
      }
      return null
    }

    setAttribute(name: string, value: string) {
      this.attributes.set(name, value)
    }

    getAttribute(name: string) {
      return this.attributes.get(name) ?? null
    }

    addEventListener() {}

    removeEventListener() {}

    querySelectorAll() {
      return []
    }
  }

  class FakeInput extends FakeElement {
    checked = false
    type = 'text'
    value = ''
    override dataset: Record<string, string | undefined> = { livecellModel: 'name', livecellEvents: 'input', livecellDebounce: '5' }

    constructor(parent: FakeElement) {
      super()
      this.parentElement = parent
    }
  }

  class FakeWebSocket {
    static readonly OPEN = 1
    static readonly CLOSING = 2
    static readonly instances: FakeWebSocket[] = []

    readyState = FakeWebSocket.OPEN
    listeners = new Map<string, (payload: object) => void>()
    sent: WireMessage[] = []

    constructor() {
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name: string, handler: (payload: object) => void) {
      this.listeners.set(name, handler)
    }

    emit(name: string, payload: object = {}) {
      this.listeners.get(name)?.(payload)
    }

    respond(message: object) {
      this.emit('message', { data: JSON.stringify(message) })
    }

    send(payload: string) {
      this.sent.push(JSON.parse(payload) as WireMessage)
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  const outer = new FakeElement()
  outer.dataset = { livecellEndpoint: '/_livecell', livecellConnection: 'connection-page-a-1', livecellPage: 'page-a-1', livecellCsrf: 'csrf-page-a-1', livecellRevision: '0', livecellCommandTransport: 'websocket' }
  const notifications = new FakeElement('lc-livecell-notifications')
  elements.set(notifications.id, notifications)
  let inner = new FakeElement('lc-page-a-1')
  inner.parentElement = outer
  elements.set(inner.id, inner)
  let link: FakeElement
  let input: FakeInput

  function controls(route?: string) {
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
    type: string
    detail: unknown

    constructor(type: string, options: { detail?: unknown } = {}) {
      this.type = type
      this.detail = options.detail
    }
  }

  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('HTMLButtonElement', class {})
  vi.stubGlobal('document', {
    activeElement: null,
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name: string, handler: (event: object) => void) => documentListeners.set(name, handler),
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? outer : null),
    querySelectorAll: () => [],
    getElementById: (id: string) => elements.get(id) ?? null,
  })
  vi.stubGlobal('navigator', { sendBeacon: () => true })
  const location = { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign() {} }
  const history = {
    pushState(_state: unknown, _title: string, url: string) {
      historyUrls.push(url)
      setLocation(url)
    },
  }
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target: FakeElement, html: string) {
        const id = html.match(/\bid="([^"]+)"/)?.[1]
        expect(id).toBeTruthy()
        elements.delete(target.id)
        target.id = defined(id, 'morph 的 id')
        target.html = html
        elements.set(target.id, target)
        if (target === notifications) {
          notifications.morphCount += 1
          return target
        }
        expect(target).toBe(inner)
        link.isConnected = false
        input.isConnected = false
        inner = target
        controls(html.match(/data-route="([^"]+)"/)?.[1])
        return target
      },
    },
    location,
    history,
    addEventListener: (name: string, handler: (event: object) => void) => windowListeners.set(name, handler),
    dispatchEvent(event: BrowserEvent) {
      if (event.type === 'livecell:connected') connected += 1
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  })
  vi.stubGlobal('history', history)
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    const id = ++frameSequence
    frames.set(id, callback)
    return id
  })
  vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id))
  vi.stubGlobal('fetch', async () => {
    throw new Error('navigation unexpectedly used HTTP')
  })

  deferAlpine(window, document)

  function setLocation(url: string) {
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
    socket: () => defined(FakeWebSocket.instances[0], 'socket'),
    setLocation,
    documentEvent(name: string, target: FakeElement) {
      documentListeners.get(name)?.({ target, type: name })
    },
    click(target: FakeElement) {
      documentListeners.get('click')?.({ target, type: 'click', button: 0, metaKey: false, ctrlKey: false, preventDefault() {} })
    },
    windowEvent(name: string) {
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
    async until(predicate: () => boolean) {
      for (let attempt = 0; attempt < 50; attempt += 1) {
        if (predicate()) return
        await Promise.resolve()
      }
      expect.unreachable('50 个微任务内条件没有成立')
    },
    expectSinglePage(page: string) {
      expect(elements.get(`lc-${page}`)).toBe(inner)
      expect([...elements.keys()].filter((id) => id.startsWith('lc-page-'))).toStrictEqual([`lc-${page}`])
      expect(inner.parentElement).toBe(outer)
    },
  }
}
