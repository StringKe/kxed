import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedHooks } from '../extensions/hooks.ts'
import { abortConditionalPasskey, applyPasskeySupport, encodeBase64Url, isConditionalMediationAvailable, isPasskeySupported, isUserCancelledError, loginPasskey, passkeyPlugin, registerPasskey, startConditionalPasskey } from '../extensions/passkey.ts'
import { bytesFrom, createPasskeyEnv, FakeElement } from './passkey-harness.mjs'

afterEach(() => {
  abortConditionalPasskey()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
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
  const env = createPasskeyEnv({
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

  const env = createPasskeyEnv({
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

  const env = createPasskeyEnv({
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
  const env = createPasskeyEnv({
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

  const env = createPasskeyEnv({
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

  vi.stubGlobal('fetch', async () => {
    throw new TypeError('Failed to fetch')
  })
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /网络/)
  assert.doesNotMatch(errorBox.textContent, /Failed to fetch/i)

  vi.stubGlobal('fetch', async () => ({
    ok: false,
    status: 502,
    text: async () => '<html><body>502 Bad Gateway</body></html>',
  }))
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /502/)
  assert.match(errorBox.textContent, /服务暂时不可用/)
  assert.doesNotMatch(errorBox.textContent, /Passkey request failed/i)

  env.fakeDocument.documentElement = { lang: 'en' }
  assert.equal(await registerPasskey(button), false)
  assert.match(errorBox.textContent, /Service temporarily unavailable \(502\)/)
})

test('page.changed aborts in-flight conditional passkey request without scanning old DOM and morph.updated syncs new scope', async () => {
  const loginTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  const signals = []
  let activeTrigger = loginTrigger
  const env = createPasskeyEnv({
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

  hooks.emit('page.changed', {})
  assert.equal(signals[0].aborted, true)
  // page.changed must not re-scan the old DOM even when a trigger still exists before morph.
  await Promise.resolve()
  assert.equal(signals.length, 1)

  activeTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  hooks.emit('morph.updated', {})
  await vi.waitFor(() => assert.equal(signals.length, 2))
  assert.equal(signals[1].aborted, false)

  dispose()
  assert.equal(signals[1].aborted, true)
})
