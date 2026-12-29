import { vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { KxedInteractions, type KxedInteractionHost } from '../interactions'

type Dataset = Record<string, string | undefined>

export class Element {
  dataset: Dataset
  parentElement: Element | null
  isConnected = true
  constructor(dataset: Dataset = {}, parentElement: Element | null = null) {
    this.dataset = dataset
    this.parentElement = parentElement
  }
  getAttribute(name: string) {
    const key = name.slice(5).replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())
    return this.dataset[key] ?? null
  }
  closest(selector: string) {
    const name = selector.match(/\[(data-[\w-]+)\]/)?.[1]
    for (let element: Element | null = this; element; element = element.parentElement) {
      if (name && element.getAttribute(name) !== null) return element
    }
    return null
  }
}

export class Input extends Element {
  nodeType = 1
  tagName = 'INPUT'
  name?: string
  value = ''
  checked = false
  type = 'text'
  disabled = false
}

export class Select extends Input {
  options: { value: string; selected: boolean }[] = []
}

export const binding = (method: string, options: object = {}) => JSON.stringify({ method, params: [], metadata: {}, ...options })

export function setup() {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  const listeners = new Map<string, (event: object) => void>()
  const calls: Parameters<KxedInteractionHost['call']>[] = []
  const updates: Parameters<KxedInteractionHost['update']>[] = []
  const errors: unknown[] = []
  let page = 'page-a'
  let updateResult: () => Promise<unknown> = () => Promise.resolve()
  vi.stubGlobal('Element', Element)
  vi.stubGlobal('HTMLElement', Element)
  vi.stubGlobal('HTMLInputElement', Input)
  vi.stubGlobal('HTMLSelectElement', Select)
  vi.stubGlobal('HTMLTextAreaElement', class extends Input {})
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown
      constructor(type: string, options: { detail?: unknown }) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', { addEventListener: (name: string, handler: (event: object) => void) => listeners.set(name, handler) })
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/a', origin: 'http://example.test' },
    dispatchEvent: (event: { detail: unknown }) => errors.push(event.detail),
    setTimeout,
    clearTimeout,
  })
  const interactions = new KxedInteractions(
    fake<KxedInteractionHost>({
      currentPage: () => page,
      call: (...args: Parameters<KxedInteractionHost['call']>) => {
        calls.push(args)
        return Promise.resolve()
      },
      update: (...args: Parameters<KxedInteractionHost['update']>) => {
        updates.push(args)
        return updateResult()
      },
    }),
  )
  interactions.start()
  return {
    calls,
    updates,
    errors,
    interactions,
    page: (value: string) => {
      page = value
    },
    rejectUpdates: (error: Error) => {
      updateResult = () => Promise.reject(error)
    },
    fire(name: string, target: Element, options: object = {}) {
      const event = {
        target,
        button: 0,
        defaultPrevented: false,
        preventDefault() {
          this.defaultPrevented = true
        },
        ...options,
      }
      defined(listeners.get(name), `${name} 监听`)(event)
      return event
    },
  }
}
