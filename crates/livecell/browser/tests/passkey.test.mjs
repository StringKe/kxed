import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedHooks } from '../extensions/hooks.ts'
import {
  abortConditionalPasskey,
  applyPasskeySupport,
  decodeBase64Url,
  decodeCreationOptions,
  decodeRequestOptions,
  encodeAuthenticationCredential,
  encodeBase64Url,
  encodeRegistrationCredential,
  isConditionalMediationAvailable,
  isPasskeySupported,
  isUserCancelledError,
  loginPasskey,
  passkeyPlugin,
  registerPasskey,
  startConditionalPasskey,
} from '../extensions/passkey.ts'

class FakeElement {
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

function bytesFrom(arr) {
  return new Uint8Array(arr).buffer
}

function createEnv({ supported = true, conditionalAvailable = false, selectors = {}, fetchImpl } = {}) {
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

afterEach(() => {
  abortConditionalPasskey()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

test('base64url encode and decode round-trip binary bytes, subarrays, and large buffers without padding', () => {
  assert.equal(encodeBase64Url(new ArrayBuffer(0)), '')
  assert.equal(decodeBase64Url('').byteLength, 0)

  const sample = new Uint8Array([0, 1, 2, 251, 252, 253, 254, 255])
  const encoded = encodeBase64Url(sample)
  assert.doesNotMatch(encoded, /[+/=]/)
  assert.deepEqual(new Uint8Array(decodeBase64Url(encoded)), sample)

  // Subarray with non-zero byteOffset
  const slice = sample.subarray(2, 6)
  assert.deepEqual(new Uint8Array(decodeBase64Url(encodeBase64Url(slice))), slice)

  // Multi-chunk buffer (> 8192 bytes)
  const big = new Uint8Array(20_000)
  for (let i = 0; i < big.length; i += 1) big[i] = i & 0xff
  assert.deepEqual(new Uint8Array(decodeBase64Url(encodeBase64Url(big))), big)
})

test('decodeCreationOptions and decodeRequestOptions decode webauthn-rs base64url fields', () => {
  const challengeB64 = encodeBase64Url(new Uint8Array([10, 20, 30]))
  const userIdB64 = encodeBase64Url(new Uint8Array([1, 2, 3, 4]))
  const credIdB64 = encodeBase64Url(new Uint8Array([9, 8, 7]))

  const creation = decodeCreationOptions({
    publicKey: {
      challenge: challengeB64,
      rp: { name: 'kxed', id: 'example.test' },
      user: { id: userIdB64, name: 'alice', displayName: 'Alice' },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
      excludeCredentials: [{ type: 'public-key', id: credIdB64, transports: ['internal'] }],
    },
  })
  assert.deepEqual(new Uint8Array(creation.challenge), new Uint8Array([10, 20, 30]))
  assert.deepEqual(new Uint8Array(creation.user.id), new Uint8Array([1, 2, 3, 4]))
  assert.deepEqual(new Uint8Array(creation.excludeCredentials[0].id), new Uint8Array([9, 8, 7]))

  const request = decodeRequestOptions({
    publicKey: {
      challenge: challengeB64,
      rpId: 'example.test',
      allowCredentials: [{ type: 'public-key', id: credIdB64 }],
    },
  })
  assert.deepEqual(new Uint8Array(request.challenge), new Uint8Array([10, 20, 30]))
  assert.deepEqual(new Uint8Array(request.allowCredentials[0].id), new Uint8Array([9, 8, 7]))

  assert.throws(() => decodeCreationOptions({}), /Invalid passkey registration options/)
  assert.throws(() => decodeRequestOptions({}), /Invalid passkey authentication options/)
})

test('credential encoders serialize registration and authentication payloads for webauthn-rs', () => {
  const reg = encodeRegistrationCredential({
    id: 'cred-1',
    rawId: bytesFrom([1, 2, 3]),
    type: 'public-key',
    authenticatorAttachment: 'platform',
    response: {
      attestationObject: bytesFrom([4, 5]),
      clientDataJSON: bytesFrom([6, 7]),
      getTransports: () => ['internal', 'hybrid'],
    },
    getClientExtensionResults: () => ({ credProps: { rk: true } }),
  })
  assert.equal(reg.id, 'cred-1')
  assert.equal(reg.rawId, encodeBase64Url(bytesFrom([1, 2, 3])))
  assert.equal(reg.type, 'public-key')
  assert.equal(reg.authenticatorAttachment, 'platform')
  assert.deepEqual(reg.response, {
    attestationObject: encodeBase64Url(bytesFrom([4, 5])),
    clientDataJSON: encodeBase64Url(bytesFrom([6, 7])),
    transports: ['internal', 'hybrid'],
  })
  assert.deepEqual(reg.extensions, { credProps: { rk: true } })

  const auth = encodeAuthenticationCredential({
    id: 'cred-1',
    rawId: bytesFrom([1, 2, 3]),
    type: 'public-key',
    response: {
      authenticatorData: bytesFrom([10, 11]),
      clientDataJSON: bytesFrom([12, 13]),
      signature: bytesFrom([14, 15]),
      userHandle: null,
    },
    getClientExtensionResults: () => ({}),
  })
  assert.deepEqual(auth.response, {
    authenticatorData: encodeBase64Url(bytesFrom([10, 11])),
    clientDataJSON: encodeBase64Url(bytesFrom([12, 13])),
    signature: encodeBase64Url(bytesFrom([14, 15])),
    userHandle: null,
  })
})

test('registerPasskey runs start -> credentials.create -> finish with CSRF and device name', async () => {
  const calls = []
  const nameInput = new FakeElement('input', {}, { value: '  MacBook Pro 1Password  ' })
  const errorBox = new FakeElement('p')
  const button = new FakeElement('button', {
    'data-kxed-passkey-register': '',
    'data-kxed-passkey-start': '/account/passkeys/register/start',
    'data-kxed-passkey-finish': '/account/passkeys/register/finish',
    'data-kxed-passkey-csrf': 'csrf-reg-1',
    'data-kxed-passkey-name-input': '#passkey-name',
    'data-kxed-passkey-error-target': '#passkey-error',
  })

  const env = createEnv({
    selectors: { '#passkey-name': nameInput, '#passkey-error': errorBox },
    fetchImpl: async (url, init) => {
      calls.push({ url, headers: init.headers, body: JSON.parse(init.body) })
      if (url.endsWith('/start')) {
        return {
          ok: true,
          status: 200,
          text: async () =>
            JSON.stringify({
              publicKey: {
                challenge: encodeBase64Url(bytesFrom([11, 22, 33])),
                rp: { name: 'kxed', id: 'example.test' },
                user: { id: encodeBase64Url(bytesFrom([44, 55])), name: 'alice', displayName: 'Alice' },
                pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
              },
            }),
        }
      }
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({ ok: true, id: 'pk-1', name: 'MacBook Pro 1Password' }),
      }
    },
  })

  env.credentials.create.mockResolvedValue({
    id: 'cred-new',
    rawId: bytesFrom([7, 8, 9]),
    type: 'public-key',
    response: {
      attestationObject: bytesFrom([21, 22]),
      clientDataJSON: bytesFrom([23, 24]),
      getTransports: () => ['internal'],
    },
    getClientExtensionResults: () => ({}),
  })

  const ok = await registerPasskey(button)
  assert.equal(ok, true)
  assert.equal(calls.length, 2)
  assert.equal(calls[0].url, '/account/passkeys/register/start')
  assert.equal(calls[0].headers['X-CSRF-Token'], 'csrf-reg-1')
  assert.deepEqual(calls[0].body, { csrf: 'csrf-reg-1' })

  assert.equal(env.credentials.create.mock.calls.length, 1)
  const createArg = env.credentials.create.mock.calls[0][0]
  assert.deepEqual(new Uint8Array(createArg.publicKey.challenge), new Uint8Array([11, 22, 33]))
  assert.deepEqual(new Uint8Array(createArg.publicKey.user.id), new Uint8Array([44, 55]))

  assert.equal(calls[1].url, '/account/passkeys/register/finish')
  assert.equal(calls[1].body.csrf, 'csrf-reg-1')
  assert.equal(calls[1].body.name, 'MacBook Pro 1Password')
  assert.deepEqual(calls[1].body.credential.response.transports, ['internal'])
  assert.equal(env.reloaded.length, 1)
  assert.equal(button.disabled, false)
  assert.equal(button.hasAttribute('data-kxed-passkey-busy'), false)
})

test('loginPasskey runs start -> credentials.get -> finish with username, remember, and redirect', async () => {
  const calls = []
  const usernameInput = new FakeElement('input', {}, { value: 'alice@example.test' })
  const rememberInput = new FakeElement('input', {}, { type: 'checkbox', checked: true })
  const button = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-start': '/account/login/passkey/start',
    'data-kxed-passkey-finish': '/account/login/passkey/finish',
    'data-kxed-passkey-csrf': 'csrf-login-1',
    'data-kxed-passkey-username-input': 'input[name="username"]',
    'data-kxed-passkey-remember-input': 'input[name="remember"]',
  })

  const env = createEnv({
    selectors: { 'input[name="username"]': usernameInput, 'input[name="remember"]': rememberInput },
    fetchImpl: async (url, init) => {
      calls.push({ url, headers: init.headers, body: JSON.parse(init.body) })
      if (url.endsWith('/start')) {
        return {
          ok: true,
          status: 200,
          text: async () =>
            JSON.stringify({
              publicKey: {
                challenge: encodeBase64Url(bytesFrom([91, 92])),
                allowCredentials: [{ type: 'public-key', id: encodeBase64Url(bytesFrom([1, 2])) }],
              },
            }),
        }
      }
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({ ok: true, redirect: '/admin' }),
      }
    },
  })

  env.credentials.get.mockResolvedValue({
    id: 'cred-1',
    rawId: bytesFrom([1, 2]),
    type: 'public-key',
    response: {
      authenticatorData: bytesFrom([31, 32]),
      clientDataJSON: bytesFrom([33, 34]),
      signature: bytesFrom([35, 36]),
      userHandle: bytesFrom([37, 38]),
    },
    getClientExtensionResults: () => ({}),
  })

  const ok = await loginPasskey(button)
  assert.equal(ok, true)
  assert.deepEqual(calls[0].body, { username: 'alice@example.test', csrf: 'csrf-login-1' })
  assert.equal(calls[1].body.remember, true)
  assert.equal(calls[1].body.credential.response.userHandle, encodeBase64Url(bytesFrom([37, 38])))
  assert.deepEqual(env.assignedUrls, ['/admin'])
  assert.equal(button.disabled, false)
})

test('conditional UI starts with mediation: conditional and aborts cleanly when explicit login is clicked', async () => {
  const conditionalButton = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/account/login/passkey/start',
    'data-kxed-passkey-finish': '/account/login/passkey/finish',
    'data-kxed-passkey-csrf': 'csrf-cond',
  })

  let capturedSignal = null
  const env = createEnv({
    supported: true,
    conditionalAvailable: true,
    selectors: { '[data-kxed-passkey-conditional]': conditionalButton },
    fetchImpl: async (url) => {
      if (url.endsWith('/start')) {
        return {
          ok: true,
          status: 200,
          text: async () => JSON.stringify({ publicKey: { challenge: encodeBase64Url(bytesFrom([5, 6, 7])) } }),
        }
      }
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({ ok: true, redirect: '/dashboard' }),
      }
    },
  })

  // First: conditional UI resolves credential and redirects
  env.credentials.get.mockImplementationOnce(async (opts) => {
    assert.equal(opts.mediation, 'conditional')
    assert.ok(opts.signal instanceof AbortSignal)
    return {
      id: 'cred-cond',
      rawId: bytesFrom([8, 9]),
      type: 'public-key',
      response: {
        authenticatorData: bytesFrom([1]),
        clientDataJSON: bytesFrom([2]),
        signature: bytesFrom([3]),
        userHandle: bytesFrom([4]),
      },
      getClientExtensionResults: () => ({}),
    }
  })

  assert.equal(await isConditionalMediationAvailable(), true)
  assert.equal(await startConditionalPasskey(conditionalButton), true)
  assert.deepEqual(env.assignedUrls, ['/dashboard'])

  // Second: pending conditional request is aborted when explicit loginPasskey is invoked
  env.credentials.get.mockImplementationOnce(
    (opts) =>
      new Promise((_, reject) => {
        capturedSignal = opts.signal
        opts.signal.addEventListener('abort', () => {
          const err = new Error('aborted')
          err.name = 'AbortError'
          reject(err)
        })
      }),
  )
  env.credentials.get.mockResolvedValueOnce(null)

  const pendingConditional = startConditionalPasskey(conditionalButton)
  await new Promise((r) => setTimeout(r, 10))
  assert.ok(capturedSignal)
  assert.equal(capturedSignal.aborted, false)

  await loginPasskey(conditionalButton)
  assert.equal(capturedSignal.aborted, true)
  assert.equal(await pendingConditional, false)
})

test('user cancellation (AbortError / NotAllowedError) silently restores button state without reporting errors', async () => {
  const errorBox = new FakeElement('p')
  errorBox.hidden = true
  const button = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-start': '/account/login/passkey/start',
    'data-kxed-passkey-finish': '/account/login/passkey/finish',
    'data-kxed-passkey-error-target': '#err',
  })

  const env = createEnv({
    selectors: { '#err': errorBox },
    fetchImpl: async () => ({
      ok: true,
      status: 200,
      text: async () => JSON.stringify({ publicKey: { challenge: encodeBase64Url(bytesFrom([1, 2])) } }),
    }),
  })

  for (const name of ['AbortError', 'NotAllowedError']) {
    const cancelErr = new Error('cancelled')
    cancelErr.name = name
    assert.equal(isUserCancelledError(cancelErr), true)
    env.credentials.get.mockRejectedValueOnce(cancelErr)

    const ok = await loginPasskey(button)
    assert.equal(ok, false)
    assert.equal(button.disabled, false)
    assert.equal(button.hasAttribute('data-kxed-passkey-busy'), false)
    assert.equal(errorBox.textContent, '')
    assert.equal(errorBox.hidden, true)
    assert.equal(env.reportedErrors.length, 0)
  }
})

test('server failure displays error message in target and reports error while restoring button state', async () => {
  const errorBox = new FakeElement('p')
  errorBox.hidden = true
  const button = new FakeElement('button', {
    'data-kxed-passkey-register': '',
    'data-kxed-passkey-start': '/account/passkeys/register/start',
    'data-kxed-passkey-finish': '/account/passkeys/register/finish',
    'data-kxed-passkey-error-target': '#err',
  })

  const env = createEnv({
    selectors: { '#err': errorBox },
    fetchImpl: async () => ({
      ok: false,
      status: 400,
      text: async () => JSON.stringify({ error: 'invalid_challenge', message: 'Challenge expired' }),
    }),
  })

  const ok = await registerPasskey(button)
  assert.equal(ok, false)
  assert.equal(errorBox.textContent, 'Challenge expired')
  assert.equal(errorBox.hidden, false)
  assert.equal(button.disabled, false)
  assert.equal(env.reportedErrors.length, 1)
})

test('unsupported environment hides passkey buttons, shows fallback and disables registration inputs', () => {
  const nameInput = new FakeElement('input', { id: 'kxed-passkey-name', name: 'name' })
  const usernameInput = new FakeElement('input', { name: 'username' })
  const regBtn = new FakeElement('button', { 'data-kxed-passkey-register': '', 'data-kxed-passkey-name-input': '#kxed-passkey-name' })
  const loginBtn = new FakeElement('button', { 'data-kxed-passkey-login': '', 'data-kxed-passkey-username-input': 'input[name="username"]' })
  const section = new FakeElement('div', { 'data-kxed-passkey-unsupported': 'hide' })
  const fallback = new FakeElement('div', { 'data-kxed-passkey-unsupported-fallback': '', hidden: '', 'aria-hidden': 'true' })
  fallback.hidden = true
  const env = createEnv({
    supported: false,
    selectors: {
      a: regBtn,
      b: loginBtn,
      c: section,
      d: fallback,
      '#kxed-passkey-name': nameInput,
      'input[name="username"]': usernameInput,
    },
  })

  assert.equal(isPasskeySupported(), false)
  const hooks = new KxedHooks()
  const dispose = passkeyPlugin.setup(hooks)
  assert.equal(regBtn.hidden, true)
  assert.equal(regBtn.getAttribute('aria-hidden'), 'true')
  assert.equal(loginBtn.hidden, true)
  assert.equal(section.hidden, true)
  assert.equal(fallback.hidden, false)
  assert.equal(fallback.hasAttribute('hidden'), false)
  assert.equal(fallback.hasAttribute('aria-hidden'), false)
  assert.equal(nameInput.disabled, true, 'registration name input should be disabled when WebAuthn is unsupported')
  assert.equal(nameInput.getAttribute('aria-disabled'), 'true')
  assert.equal(usernameInput.disabled, false, 'login username input must stay enabled for password fallback')
  assert.equal(env.reportedErrors.length, 0)

  // Clicking a hidden/unsupported button never throws
  const click = env.listeners.get('click')
  assert.equal(typeof click, 'function')
  click({ defaultPrevented: false, target: loginBtn, preventDefault() {} })
  applyPasskeySupport(regBtn)
  dispose()
})

test('passkey errors localize InvalidStateError, network failure, and non-JSON 5xx responses without leaking raw DOMException in Chinese', async () => {
  const errorBox = new FakeElement('p')
  errorBox.hidden = true
  const button = new FakeElement('button', {
    'data-kxed-passkey-register': '',
    'data-kxed-passkey-start': '/account/passkeys/register/start',
    'data-kxed-passkey-finish': '/account/passkeys/register/finish',
    'data-kxed-passkey-error-target': '#err',
  })

  // 1) InvalidStateError in zh-CN
  const env = createEnv({
    selectors: { '#err': errorBox },
    fetchImpl: async () => ({
      ok: true,
      status: 200,
      text: async () =>
        JSON.stringify({
          publicKey: {
            challenge: encodeBase64Url(bytesFrom([1, 2])),
            user: { id: encodeBase64Url(bytesFrom([3, 4])), name: 'alice', displayName: 'Alice' },
          },
        }),
    }),
  })
  env.fakeDocument.documentElement = { lang: 'zh-CN' }

  const dupErr = new Error('The authenticator was previously registered')
  dupErr.name = 'InvalidStateError'
  env.credentials.create.mockRejectedValueOnce(dupErr)
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /已绑定/)
  assert.doesNotMatch(errorBox.textContent, /authenticator|InvalidStateError/i)

  // 2) Network TypeError in zh-CN
  vi.stubGlobal('fetch', async () => {
    throw new TypeError('Failed to fetch')
  })
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /网络/)
  assert.doesNotMatch(errorBox.textContent, /Failed to fetch/i)

  // 3) Non-JSON 502 HTML gateway error in zh-CN
  vi.stubGlobal('fetch', async () => ({
    ok: false,
    status: 502,
    text: async () => '<html><body>502 Bad Gateway</body></html>',
  }))
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /502/)
  assert.match(errorBox.textContent, /服务暂时不可用/)
  assert.doesNotMatch(errorBox.textContent, /Passkey request failed/i)

  // 4) Non-JSON 502 in English
  env.fakeDocument.documentElement = { lang: 'en' }
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /Service temporarily unavailable \(502\)/)
})

test('page.changed aborts in-flight conditional passkey request and re-syncs new document scope', async () => {
  const loginTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  const signals = []
  let activeTrigger = loginTrigger
  const env = createEnv({
    supported: true,
    conditionalAvailable: true,
    fetchImpl: async (_url, init) => {
      signals.push(init.signal)
      return new Promise(() => {})
    },
  })
  env.fakeDocument.querySelector = (selector) => (selector === '[data-kxed-passkey-conditional]' ? activeTrigger : null)

  const hooks = new KxedHooks()
  const dispose = passkeyPlugin.setup(hooks)
  await vi.waitFor(() => assert.equal(signals.length, 1))
  assert.equal(signals[0].aborted, false)

  // Navigating away via SPA page.changed aborts the pending conditional request
  activeTrigger = null
  hooks.emit('page.changed', {})
  assert.equal(signals[0].aborted, true)

  // Navigating back to a page with a conditional trigger starts a fresh request
  activeTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  hooks.emit('page.changed', {})
  await vi.waitFor(() => assert.equal(signals.length, 2))
  assert.equal(signals[1].aborted, false)

  dispose()
  assert.equal(signals[1].aborted, true)
})
