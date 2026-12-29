import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { abortConditionalPasskey, loginPasskey, registerPasskey } from '../passkey'
import { decodeCreationOptions, decodeRequestOptions, isPasskeySupported } from '../passkey-codec'
import { b64url, createPasskeyEnv, fakeCredential, FakeElement } from '#tests/passkey-harness'

afterEach(() => {
  abortConditionalPasskey()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

test('decodeCreationOptions and decodeRequestOptions hand the unwrapped publicKey JSON to the native parsers', () => {
  createPasskeyEnv()
  const creationJson = { challenge: b64url([10, 20, 30]), rp: { name: 'kxed', id: 'example.test' }, user: { id: b64url([1, 2, 3, 4]), name: 'alice', displayName: 'Alice' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }] }
  const creation = decodeCreationOptions({ publicKey: creationJson })
  assert.deepEqual(new Uint8Array(creation.challenge), new Uint8Array([10, 20, 30]))
  assert.deepEqual(new Uint8Array(creation.user.id), new Uint8Array([1, 2, 3, 4]))
  assert.deepEqual(new Uint8Array(decodeCreationOptions(creationJson).challenge), new Uint8Array([10, 20, 30]))

  const request = decodeRequestOptions({ publicKey: { challenge: b64url([10, 20, 30]), rpId: 'example.test', allowCredentials: [{ type: 'public-key', id: b64url([9, 8, 7]) }] } })
  assert.deepEqual(new Uint8Array(request.challenge), new Uint8Array([10, 20, 30]))
  assert.deepEqual(new Uint8Array(request.allowCredentials[0].id), new Uint8Array([9, 8, 7]))
})

test('invalid server options show the invalid-options message instead of a network error', async () => {
  const errorBox = new FakeElement('p')
  const attrs = { 'data-kxed-passkey-start': '/start', 'data-kxed-passkey-finish': '/finish', 'data-kxed-passkey-error-target': '#err' }
  const register = new FakeElement('button', { 'data-kxed-passkey-register': '', ...attrs })
  const login = new FakeElement('button', { 'data-kxed-passkey-login': '', ...attrs })
  createPasskeyEnv({ selectors: { '#err': errorBox }, fetchImpl: async () => ({ ok: true, status: 200, text: async () => '{}' }) })

  assert.equal(await registerPasskey(register), false)
  assert.equal(errorBox.textContent, 'Invalid passkey registration options')
  assert.equal(await loginPasskey(login), false)
  assert.equal(errorBox.textContent, 'Invalid passkey authentication options')
})

test('isPasskeySupported is false when the browser lacks the native JSON parsers', () => {
  createPasskeyEnv({ nativeJson: false })
  assert.equal(isPasskeySupported(), false)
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

  const env = createPasskeyEnv({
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
                challenge: b64url([11, 22, 33]),
                rp: { name: 'kxed', id: 'example.test' },
                user: { id: b64url([44, 55]), name: 'alice', displayName: 'Alice' },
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

  env.credentials.create.mockResolvedValue(fakeCredential('cred-new', { attestationObject: b64url([21, 22]), clientDataJSON: b64url([23, 24]), transports: ['internal'] }))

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
  assert.equal(calls[1].body.credential.id, 'cred-new')
  assert.deepEqual(calls[1].body.credential.response.transports, ['internal'])
  assert.deepEqual(calls[1].body.credential.clientExtensionResults, {})
  assert.equal(env.reloaded.length, 1)
  assert.equal(button.disabled, false)
  assert.equal(button.hasAttribute('data-kxed-passkey-busy'), false)
})

test('loginPasskey refuses a javascript: redirect from the finish response', async () => {
  const button = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-start': '/account/login/passkey/start',
    'data-kxed-passkey-finish': '/account/login/passkey/finish',
  })
  const env = createPasskeyEnv({
    fetchImpl: async (url) => ({
      ok: true,
      status: 200,
      text: async () => JSON.stringify(url.endsWith('/start') ? { publicKey: { challenge: b64url([1]) } } : { ok: true, redirect: 'java\tscript:alert(1)' }),
    }),
  })
  env.credentials.get.mockResolvedValue(fakeCredential('c'))
  await loginPasskey(button)
  assert.deepEqual(env.assignedUrls, [])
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

  const env = createPasskeyEnv({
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
                challenge: b64url([91, 92]),
                allowCredentials: [{ type: 'public-key', id: b64url([1, 2]) }],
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

  env.credentials.get.mockResolvedValue(fakeCredential('cred-1', { authenticatorData: b64url([31, 32]), clientDataJSON: b64url([33, 34]), signature: b64url([35, 36]), userHandle: b64url([37, 38]) }))

  const ok = await loginPasskey(button)
  assert.equal(ok, true)
  assert.deepEqual(calls[0].body, { username: 'alice@example.test', csrf: 'csrf-login-1' })
  assert.deepEqual(new Uint8Array(env.credentials.get.mock.calls[0][0].publicKey.allowCredentials[0].id), new Uint8Array([1, 2]))
  assert.equal(calls[1].body.remember, true)
  assert.equal(calls[1].body.credential.response.userHandle, b64url([37, 38]))
  assert.deepEqual(env.assignedUrls, ['/admin'])
  assert.equal(button.disabled, false)
})
