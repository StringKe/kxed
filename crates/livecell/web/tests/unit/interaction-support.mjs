import { vi } from 'vite-plus/test'
import { KxedInteractions } from '../../src/dom/interactions.ts'

export class Element {
  constructor(dataset = {}, parentElement = null) {
    this.dataset = dataset
    this.parentElement = parentElement
    this.isConnected = true
  }
  getAttribute(name) {
    const key = name.slice(5).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())
    return this.dataset[key] ?? null
  }
  closest(selector) {
    const name = selector.match(/\[(data-[\w-]+)\]/)?.[1]
    for (let element = this; element; element = element.parentElement) {
      if (name && element.getAttribute(name) !== null) return element
    }
    return null
  }
}

export class Input extends Element {
  constructor(dataset = {}, parentElement = null) {
    super(dataset, parentElement)
    this.nodeType = 1
    this.tagName = 'INPUT'
    this.value = ''
    this.checked = false
    this.type = 'text'
    this.disabled = false
  }
}

export const binding = (method, options = {}) => JSON.stringify({ method, params: [], metadata: {}, ...options })

export function setup() {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  const listeners = new Map()
  const calls = []
  const updates = []
  const errors = []
  let page = 'page-a'
  let updateResult = () => Promise.resolve()
  vi.stubGlobal('Element', Element)
  vi.stubGlobal('HTMLElement', Element)
  vi.stubGlobal('HTMLInputElement', Input)
  vi.stubGlobal('HTMLSelectElement', class extends Input {})
  vi.stubGlobal('HTMLTextAreaElement', class extends Input {})
  vi.stubGlobal(
    'CustomEvent',
    class {
      constructor(type, options) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', { addEventListener: (name, handler) => listeners.set(name, handler) })
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/a', origin: 'http://example.test' },
    dispatchEvent: (event) => errors.push(event.detail),
    setTimeout,
    clearTimeout,
  })
  const interactions = new KxedInteractions({
    currentPage: () => page,
    call: (...args) => {
      calls.push(args)
      return Promise.resolve()
    },
    update: (...args) => {
      updates.push(args)
      return updateResult()
    },
  })
  interactions.start()
  return {
    calls,
    updates,
    errors,
    interactions,
    page: (value) => {
      page = value
    },
    rejectUpdates: (error) => {
      updateResult = () => Promise.reject(error)
    },
    fire(name, target, options = {}) {
      const event = {
        target,
        button: 0,
        defaultPrevented: false,
        preventDefault() {
          this.defaultPrevented = true
        },
        ...options,
      }
      listeners.get(name)(event)
      return event
    },
  }
}
