import { vi } from 'vite-plus/test'

export class FakeElement {
  constructor(tag, attrs = {}, extras = {}) {
    this.tagName = tag.toUpperCase()
    this.attrs = new Map(Object.entries(attrs))
    this.hidden = false
    this.disabled = false
    this.textContent = ''
    this.value = extras.value ?? ''
    this.type = extras.type ?? ''
    this.checked = extras.checked ?? false
    this.dataset = extras.dataset ?? {}
    this._form = extras.form ?? null
    this._children = extras.children ?? []
  }

  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null
  }

  hasAttribute(name) {
    return this.attrs.has(name)
  }

  setAttribute(name, value) {
    this.attrs.set(name, String(value))
  }

  removeAttribute(name) {
    this.attrs.delete(name)
  }

  matches(selector) {
    return selector
      .split(',')
      .map((s) => s.trim())
      .some((part) => {
        const eq = /^\[([^=\]]+)="([^"]+)"\]$/.exec(part)
        if (eq) return this.getAttribute(eq[1]) === eq[2]
        const attr = /^\[([^\]]+)\]$/.exec(part)
        if (attr) return this.hasAttribute(attr[1])
        return false
      })
  }

  closest(selector) {
    if (selector === 'form') return this._form
    return this.matches(selector) ? this : null
  }

  querySelector(selector) {
    for (const child of this._children) {
      if (child.matches?.(selector)) return child
    }
    return null
  }

  querySelectorAll(selector) {
    return this._children.filter((child) => child.matches?.(selector))
  }
}

export function bytesFrom(arr) {
  return new Uint8Array(arr).buffer
}

export function b64url(arr) {
  return Buffer.from(arr).toString('base64url')
}

const bin = (text) => new Uint8Array(Buffer.from(text, 'base64url')).buffer
const bindAll = (list) => list?.map((item) => ({ ...item, id: bin(item.id) }))

// 浏览器原生 parse*FromJSON 的最小替身：只解码 base64url 字段。
export function parseCreationOptionsFromJSON(json) {
  return { ...json, challenge: bin(json.challenge), user: { ...json.user, id: bin(json.user.id) }, excludeCredentials: bindAll(json.excludeCredentials) }
}

export function parseRequestOptionsFromJSON(json) {
  return { ...json, challenge: bin(json.challenge), allowCredentials: bindAll(json.allowCredentials) }
}

// 原生 PublicKeyCredential.toJSON() 的替身：字段名与浏览器一致，服务端只看 JSON。
export function fakeCredential(id, response = {}, extra = {}) {
  const json = { id, rawId: b64url([1]), type: 'public-key', response, clientExtensionResults: {}, ...extra }
  return { ...json, toJSON: () => json }
}

export function createPasskeyEnv({ supported = true, conditionalAvailable = false, nativeJson = true, selectors = {}, fetchImpl } = {}) {
  const listeners = new Map()
  const assignedUrls = []
  const reloaded = []
  const reportedErrors = []

  const credentials = {
    create: vi.fn(),
    get: vi.fn(),
  }

  const fakeWindow = {
    location: {
      assign: (url) => assignedUrls.push(url),
      reload: () => reloaded.push(true),
    },
    dispatchEvent: (event) => {
      if (event?.type === 'livecell:error') reportedErrors.push(event.detail)
      return true
    },
  }

  const fakeDocument = {
    querySelector: (selector) => selectors[selector] ?? null,
    querySelectorAll: (selector) => {
      const result = []
      for (const el of Object.values(selectors)) {
        if (el?.matches?.(selector)) result.push(el)
      }
      return result
    },
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type) => listeners.delete(type),
  }

  vi.stubGlobal('window', fakeWindow)
  vi.stubGlobal('document', fakeDocument)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal(
    'CustomEvent',
    class {
      constructor(type, init) {
        this.type = type
        this.detail = init?.detail
      }
    },
  )

  if (supported) {
    class MockPublicKeyCredential {}
    if (nativeJson) {
      MockPublicKeyCredential.parseCreationOptionsFromJSON = parseCreationOptionsFromJSON
      MockPublicKeyCredential.parseRequestOptionsFromJSON = parseRequestOptionsFromJSON
    }
    MockPublicKeyCredential.isConditionalMediationAvailable = vi.fn().mockResolvedValue(conditionalAvailable)
    vi.stubGlobal('PublicKeyCredential', MockPublicKeyCredential)
    vi.stubGlobal('navigator', { credentials })
  } else {
    vi.stubGlobal('PublicKeyCredential', undefined)
    vi.stubGlobal('navigator', {})
  }

  if (fetchImpl) vi.stubGlobal('fetch', fetchImpl)

  return { listeners, assignedUrls, reloaded, reportedErrors, credentials, fakeDocument }
}
