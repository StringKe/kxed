import { vi } from 'vite-plus/test'

interface FakeExtras {
  value?: string
  type?: string
  checked?: boolean
  dataset?: Record<string, string | undefined>
  form?: FakeElement
  children?: FakeElement[]
}

export class FakeElement {
  readonly tagName: string
  readonly attrs: Map<string, string>
  hidden = false
  disabled = false
  textContent = ''
  value: string
  type: string
  checked: boolean
  readonly dataset: Record<string, string | undefined>
  readonly _form: FakeElement | null
  readonly _children: FakeElement[]

  constructor(tag: string, attrs: Record<string, string> = {}, extras: FakeExtras = {}) {
    this.tagName = tag.toUpperCase()
    this.attrs = new Map(Object.entries(attrs))
    this.value = extras.value ?? ''
    this.type = extras.type ?? ''
    this.checked = extras.checked ?? false
    this.dataset = extras.dataset ?? {}
    this._form = extras.form ?? null
    this._children = extras.children ?? []
  }

  getAttribute(name: string) {
    return this.attrs.get(name) ?? null
  }

  hasAttribute(name: string) {
    return this.attrs.has(name)
  }

  setAttribute(name: string, value: unknown) {
    this.attrs.set(name, String(value as string | number | boolean))
  }

  removeAttribute(name: string) {
    this.attrs.delete(name)
  }

  matches(selector: string) {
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

  closest(selector: string) {
    if (selector === 'form') return this._form
    return this.matches(selector) ? this : null
  }

  querySelector(selector: string) {
    for (const child of this._children) {
      if (child.matches?.(selector)) return child
    }
    return null
  }

  querySelectorAll(selector: string) {
    return this._children.filter((child) => child.matches?.(selector))
  }
}

export function bytesFrom(arr: number[]) {
  return new Uint8Array(arr).buffer
}

export function b64url(arr: number[]) {
  return Buffer.from(arr).toString('base64url')
}

const bin = (text: string) => new Uint8Array(Buffer.from(text, 'base64url')).buffer
const bindAll = (list?: PublicKeyCredentialDescriptorJSON[]) => list?.map((item) => ({ ...item, id: bin(item.id) }))

// 浏览器原生 parse*FromJSON 的最小替身：只解码 base64url 字段。
export function parseCreationOptionsFromJSON(json: PublicKeyCredentialCreationOptionsJSON) {
  return { ...json, challenge: bin(json.challenge), user: { ...json.user, id: bin(json.user.id) }, excludeCredentials: bindAll(json.excludeCredentials) }
}

export function parseRequestOptionsFromJSON(json: PublicKeyCredentialRequestOptionsJSON) {
  return { ...json, challenge: bin(json.challenge), allowCredentials: bindAll(json.allowCredentials) }
}

// 原生 PublicKeyCredential.toJSON() 的替身：字段名与浏览器一致，服务端只看 JSON。
export function fakeCredential(id: string, response: Record<string, unknown> = {}, extra: Record<string, unknown> = {}) {
  const json = { id, rawId: b64url([1]), type: 'public-key', response, clientExtensionResults: {}, ...extra }
  return { ...json, toJSON: () => json }
}

type FakeCredential = ReturnType<typeof fakeCredential>

/** 被测代码发出的请求；body 只有带 JSON 的请求才有。 */
export interface PasskeyRequestInit {
  method: string
  headers: Record<string, string>
  body: string
  credentials?: RequestCredentials
  signal?: AbortSignal
}

interface PasskeyEnvOptions {
  supported?: boolean
  conditionalAvailable?: boolean
  nativeJson?: boolean
  selectors?: Record<string, FakeElement>
  fetchImpl?: (url: string, init: PasskeyRequestInit) => Promise<object>
}

export function createPasskeyEnv({ supported = true, conditionalAvailable = false, nativeJson = true, selectors = {}, fetchImpl }: PasskeyEnvOptions = {}) {
  const listeners = new Map<string, (event: object) => unknown>()
  const assignedUrls: string[] = []
  const reloaded: boolean[] = []
  const reportedErrors: unknown[] = []

  const credentials = {
    create: vi.fn<(options: { publicKey: PublicKeyCredentialCreationOptions }) => Promise<FakeCredential | null>>(),
    get: vi.fn<(options: { publicKey: PublicKeyCredentialRequestOptions; mediation?: string; signal?: AbortSignal }) => Promise<FakeCredential | null>>(),
  }

  const fakeWindow = {
    location: {
      assign: (url: string) => assignedUrls.push(url),
      reload: () => reloaded.push(true),
    },
    dispatchEvent: (event?: CustomEvent<unknown>) => {
      if (event?.type === 'livecell:error') reportedErrors.push(event.detail)
      return true
    },
  }

  const fakeDocument = {
    querySelector: (selector: string) => selectors[selector] ?? null,
    querySelectorAll: (selector: string) => {
      const result: FakeElement[] = []
      for (const el of Object.values(selectors)) {
        if (el?.matches?.(selector)) result.push(el)
      }
      return result
    },
    addEventListener: (type: string, fn: (event: object) => unknown) => listeners.set(type, fn),
    removeEventListener: (type: string) => listeners.delete(type),
  }

  vi.stubGlobal('window', fakeWindow)
  vi.stubGlobal('document', fakeDocument)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal(
    'CustomEvent',
    class {
      readonly type: string
      readonly detail: unknown
      constructor(type: string, init?: { detail?: unknown }) {
        this.type = type
        this.detail = init?.detail
      }
    },
  )

  if (supported) {
    class MockPublicKeyCredential {
      static isConditionalMediationAvailable = vi.fn<() => Promise<boolean>>().mockResolvedValue(conditionalAvailable)
    }
    if (nativeJson) Object.assign(MockPublicKeyCredential, { parseCreationOptionsFromJSON, parseRequestOptionsFromJSON })
    vi.stubGlobal('PublicKeyCredential', MockPublicKeyCredential)
    vi.stubGlobal('navigator', { credentials })
  } else {
    vi.stubGlobal('PublicKeyCredential', undefined)
    vi.stubGlobal('navigator', {})
  }

  if (fetchImpl) vi.stubGlobal('fetch', fetchImpl)

  return { listeners, assignedUrls, reloaded, reportedErrors, credentials, fakeDocument }
}
