import { afterEach, expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { abortConditionalPasskey, loginPasskey, registerPasskey } from '../passkey'
import { decodeCreationOptions, decodeRequestOptions, isPasskeySupported } from '../passkey-codec'
import { b64url, createPasskeyEnv, fakeCredential, FakeElement } from '#tests/passkey-harness'

const asElement = (element: FakeElement) => fake<HTMLElement>(element)

interface CeremonyCall {
  url: string
  headers: Record<string, string>
  body: { csrf?: string; name?: string; remember?: boolean; credential?: { id: string; response: { transports?: string[]; userHandle?: string }; clientExtensionResults: object } }
}

afterEach(() => {
  abortConditionalPasskey()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it('decodeCreationOptions 与 decodeRequestOptions 把解包后的 publicKey JSON 交给原生解析器', () => {
  createPasskeyEnv()
  const creationJson = { challenge: b64url([10, 20, 30]), rp: { name: 'kxed', id: 'example.test' }, user: { id: b64url([1, 2, 3, 4]), name: 'alice', displayName: 'Alice' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }] }
  const creation = decodeCreationOptions({ publicKey: creationJson })
  expect(new Uint8Array(creation.challenge as ArrayBuffer)).toStrictEqual(new Uint8Array([10, 20, 30]))
  expect(new Uint8Array(creation.user.id as ArrayBuffer)).toStrictEqual(new Uint8Array([1, 2, 3, 4]))
  expect(new Uint8Array(decodeCreationOptions(creationJson).challenge as ArrayBuffer)).toStrictEqual(new Uint8Array([10, 20, 30]))

  const request = decodeRequestOptions({ publicKey: { challenge: b64url([10, 20, 30]), rpId: 'example.test', allowCredentials: [{ type: 'public-key', id: b64url([9, 8, 7]) }] } })
  expect(new Uint8Array(request.challenge as ArrayBuffer)).toStrictEqual(new Uint8Array([10, 20, 30]))
  expect(new Uint8Array(defined(request.allowCredentials, '允许的凭据')[0].id as ArrayBuffer)).toStrictEqual(new Uint8Array([9, 8, 7]))
})

it('服务端返回的选项无效时提示选项无效，不提示网络错误', async () => {
  const errorBox = new FakeElement('p')
  const attrs = { 'data-kxed-passkey-start': '/start', 'data-kxed-passkey-finish': '/finish', 'data-kxed-passkey-error-target': '#err' }
  const register = new FakeElement('button', { 'data-kxed-passkey-register': '', ...attrs })
  const login = new FakeElement('button', { 'data-kxed-passkey-login': '', ...attrs })
  createPasskeyEnv({ selectors: { '#err': errorBox }, fetchImpl: async () => ({ ok: true, status: 200, text: async () => '{}' }) })

  expect(await registerPasskey(asElement(register))).toBe(false)
  expect(errorBox.textContent).toBe('Invalid passkey registration options')
  expect(await loginPasskey(asElement(login))).toBe(false)
  expect(errorBox.textContent).toBe('Invalid passkey authentication options')
})

it('浏览器缺少原生 JSON 解析器时 isPasskeySupported 返回 false', () => {
  createPasskeyEnv({ nativeJson: false })
  expect(isPasskeySupported()).toBe(false)
})

it('registerPasskey 带 CSRF 与设备名称依次执行 start -> credentials.create -> finish', async () => {
  const calls: CeremonyCall[] = []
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

  const ok = await registerPasskey(asElement(button))
  expect(ok).toBe(true)
  expect(calls.length).toBe(2)
  expect(calls[0].url).toBe('/account/passkeys/register/start')
  expect(calls[0].headers['X-CSRF-Token']).toBe('csrf-reg-1')
  expect(calls[0].body).toStrictEqual({ csrf: 'csrf-reg-1' })

  expect(env.credentials.create.mock.calls.length).toBe(1)
  const createArg = env.credentials.create.mock.calls[0][0]
  expect(new Uint8Array(createArg.publicKey.challenge as ArrayBuffer)).toStrictEqual(new Uint8Array([11, 22, 33]))
  expect(new Uint8Array(createArg.publicKey.user.id as ArrayBuffer)).toStrictEqual(new Uint8Array([44, 55]))

  expect(calls[1].url).toBe('/account/passkeys/register/finish')
  expect(calls[1].body.csrf).toBe('csrf-reg-1')
  expect(calls[1].body.name).toBe('MacBook Pro 1Password')
  expect(calls[1].body.credential?.id).toBe('cred-new')
  expect(calls[1].body.credential?.response.transports).toStrictEqual(['internal'])
  expect(calls[1].body.credential?.clientExtensionResults).toStrictEqual({})
  expect(env.reloaded.length).toBe(1)
  expect(button.disabled).toBe(false)
  expect(button.hasAttribute('data-kxed-passkey-busy')).toBe(false)
})

it('loginPasskey 拒绝 finish 响应给出的 javascript: 跳转地址', async () => {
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
  await loginPasskey(asElement(button))
  expect(env.assignedUrls).toStrictEqual([])
})

it('loginPasskey 带用户名与记住我依次执行 start -> credentials.get -> finish，成功后跳转', async () => {
  const calls: CeremonyCall[] = []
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

  const ok = await loginPasskey(asElement(button))
  expect(ok).toBe(true)
  expect(calls[0].body).toStrictEqual({ username: 'alice@example.test', csrf: 'csrf-login-1' })
  expect(new Uint8Array(defined(env.credentials.get.mock.calls[0][0].publicKey.allowCredentials, '允许的凭据')[0].id as ArrayBuffer)).toStrictEqual(new Uint8Array([1, 2]))
  expect(calls[1].body.remember).toBe(true)
  expect(calls[1].body.credential?.response.userHandle).toBe(b64url([37, 38]))
  expect(env.assignedUrls).toStrictEqual(['/admin'])
  expect(button.disabled).toBe(false)
})
