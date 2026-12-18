import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { abortConditionalPasskey, decodeBase64Url, decodeCreationOptions, decodeRequestOptions, encodeAuthenticationCredential, encodeBase64Url, encodeRegistrationCredential, loginPasskey, registerPasskey } from '../extensions/passkey.ts'
import { bytesFrom, createPasskeyEnv, FakeElement } from './passkey-harness.mjs'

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
      text: async () => JSON.stringify(url.endsWith('/start') ? { publicKey: { challenge: encodeBase64Url(bytesFrom([1])) } } : { ok: true, redirect: 'java\tscript:alert(1)' }),
    }),
  })
  env.credentials.get.mockResolvedValue({
    id: 'c',
    rawId: bytesFrom([1]),
    type: 'public-key',
    response: { authenticatorData: bytesFrom([1]), clientDataJSON: bytesFrom([1]), signature: bytesFrom([1]), userHandle: null },
    getClientExtensionResults: () => ({}),
  })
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
