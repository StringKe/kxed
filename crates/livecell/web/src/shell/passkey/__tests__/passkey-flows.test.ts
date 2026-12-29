import { afterEach, expect, it, vi } from 'vite-plus/test'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { abortConditionalPasskey, applyPasskeySupport, loginPasskey, passkeyPlugin, registerPasskey, startConditionalPasskey } from '../passkey'
import { isConditionalMediationAvailable, isPasskeySupported, isUserCancelledError } from '../passkey-codec'
import { b64url, createPasskeyEnv, fakeCredential, FakeElement } from '#tests/passkey-harness'

const asElement = (element: FakeElement) => fake<HTMLElement>(element)

// 插件只用 hook 订阅生命周期事件。
const setupPlugin = (hooks: KxedHooks) => defined(passkeyPlugin.setup(fake<KxedBrowser>({ hook: hooks.hook.bind(hooks) })), '卸载函数')

afterEach(() => {
  abortConditionalPasskey()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it('条件式 UI 以 mediation: conditional 发起，点击显式登录时干净地中止', async () => {
  const conditionalButton = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/account/login/passkey/start',
    'data-kxed-passkey-finish': '/account/login/passkey/finish',
    'data-kxed-passkey-csrf': 'csrf-cond',
  })

  let capturedSignal: AbortSignal | undefined
  const env = createPasskeyEnv({
    supported: true,
    conditionalAvailable: true,
    selectors: { '[data-kxed-passkey-conditional]': conditionalButton },
    fetchImpl: async (url) => {
      if (url.endsWith('/start')) {
        return {
          ok: true,
          status: 200,
          text: async () => JSON.stringify({ publicKey: { challenge: b64url([5, 6, 7]) } }),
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
    expect(opts.mediation).toBe('conditional')
    expect(opts.signal instanceof AbortSignal).toBeTruthy()
    return fakeCredential('cred-cond')
  })

  expect(await isConditionalMediationAvailable()).toBe(true)
  expect(await startConditionalPasskey(asElement(conditionalButton))).toBe(true)
  expect(env.assignedUrls).toStrictEqual(['/dashboard'])

  env.credentials.get.mockImplementationOnce(
    (opts) =>
      new Promise((_, reject) => {
        capturedSignal = defined(opts.signal, '中止信号')
        capturedSignal.addEventListener('abort', () => {
          const err = new Error('aborted')
          err.name = 'AbortError'
          reject(err)
        })
      }),
  )
  env.credentials.get.mockResolvedValueOnce(null)

  const pendingConditional = startConditionalPasskey(asElement(conditionalButton))
  await new Promise((r) => setTimeout(r, 10))
  expect(capturedSignal).toBeTruthy()
  expect(capturedSignal?.aborted).toBe(false)

  await loginPasskey(asElement(conditionalButton))
  expect(capturedSignal?.aborted).toBe(true)
  expect(await pendingConditional).toBe(false)
})

it('用户取消（AbortError、NotAllowedError）时静默恢复按钮状态，不上报错误', async () => {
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
      text: async () => JSON.stringify({ publicKey: { challenge: b64url([1, 2]) } }),
    }),
  })

  for (const name of ['AbortError', 'NotAllowedError']) {
    const cancelErr = new Error('cancelled')
    cancelErr.name = name
    expect(isUserCancelledError(cancelErr)).toBe(true)
    env.credentials.get.mockRejectedValueOnce(cancelErr)

    const ok = await loginPasskey(asElement(button))
    expect(ok).toBe(false)
    expect(button.disabled).toBe(false)
    expect(button.hasAttribute('data-kxed-passkey-busy')).toBe(false)
    expect(errorBox.textContent).toBe('')
    expect(errorBox.hidden).toBe(true)
    expect(env.reportedErrors.length).toBe(0)
  }
})

it('服务端失败时在目标元素显示错误信息、上报错误并恢复按钮状态', async () => {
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

  const ok = await registerPasskey(asElement(button))
  expect(ok).toBe(false)
  expect(errorBox.textContent).toBe('Challenge expired')
  expect(errorBox.hidden).toBe(false)
  expect(button.disabled).toBe(false)
  expect(env.reportedErrors.length).toBe(1)
})

it('环境不支持时隐藏 passkey 按钮、显示回退内容并禁用注册用输入框', () => {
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

  expect(isPasskeySupported()).toBe(false)
  const hooks = new KxedHooks()
  const dispose = setupPlugin(hooks)
  expect(regBtn.hidden).toBe(true)
  expect(regBtn.getAttribute('aria-hidden')).toBe('true')
  expect(loginBtn.hidden).toBe(true)
  expect(section.hidden).toBe(true)
  expect(fallback.hidden).toBe(false)
  expect(fallback.hasAttribute('hidden')).toBe(false)
  expect(fallback.hasAttribute('aria-hidden')).toBe(false)
  expect(nameInput.disabled, '不支持 WebAuthn 时注册名称输入框应禁用').toBe(true)
  expect(nameInput.getAttribute('aria-disabled')).toBe('true')
  expect(usernameInput.disabled, '登录用户名输入框必须保持可用，供密码登录回退').toBe(false)
  expect(env.reportedErrors.length).toBe(0)

  const click = env.listeners.get('click')
  expect(typeof click).toBe('function')
  defined(click, 'click 监听')({ defaultPrevented: false, target: loginBtn, preventDefault() {} })
  applyPasskeySupport(asElement(regBtn))
  dispose()
})

it('InvalidStateError、网络失败与非 JSON 的 5xx 响应按页面语言提示，中文页面不露出原始 DOMException', async () => {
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
            challenge: b64url([1, 2]),
            user: { id: b64url([3, 4]), name: 'alice', displayName: 'Alice' },
          },
        }),
    }),
  })
  Object.assign(env.fakeDocument, { documentElement: { lang: 'zh-CN' } })

  const dupErr = new Error('The authenticator was previously registered')
  dupErr.name = 'InvalidStateError'
  env.credentials.create.mockRejectedValueOnce(dupErr)
  expect(await registerPasskey(asElement(button))).toBe(false)
  expect(errorBox.textContent).toMatch(/已绑定/)
  expect(errorBox.textContent).not.toMatch(/authenticator|InvalidStateError/i)

  vi.stubGlobal('fetch', async () => {
    throw new TypeError('Failed to fetch')
  })
  expect(await registerPasskey(asElement(button))).toBe(false)
  expect(errorBox.textContent).toMatch(/网络/)
  expect(errorBox.textContent).not.toMatch(/Failed to fetch/i)

  vi.stubGlobal('fetch', async () => ({
    ok: false,
    status: 502,
    text: async () => '<html><body>502 Bad Gateway</body></html>',
  }))
  expect(await registerPasskey(asElement(button))).toBe(false)
  expect(errorBox.textContent).toMatch(/502/)
  expect(errorBox.textContent).toMatch(/服务暂时不可用/)
  expect(errorBox.textContent).not.toMatch(/Passkey request failed/i)

  Object.assign(env.fakeDocument, { documentElement: { lang: 'en' } })
  expect(await registerPasskey(asElement(button))).toBe(false)
  expect(errorBox.textContent).toMatch(/Service temporarily unavailable \(502\)/)
})

it('page.changed 中止进行中的条件式请求且不扫描旧 DOM，morph.updated 按新内容重新发起', async () => {
  const loginTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  const signals: AbortSignal[] = []
  let activeTrigger = loginTrigger
  const env = createPasskeyEnv({
    supported: true,
    conditionalAvailable: true,
    fetchImpl: async (_url, init) => {
      signals.push(defined(init.signal, '中止信号'))
      return new Promise<object>(() => {})
    },
  })
  Object.assign(env.fakeDocument, { querySelector: (selector: string) => (selector === '[data-kxed-passkey-conditional]' ? activeTrigger : null) })

  const hooks = new KxedHooks()
  const dispose = setupPlugin(hooks)
  await vi.waitFor(() => expect(signals.length).toBe(1))
  expect(signals[0].aborted).toBe(false)

  hooks.emit('page.changed', {})
  expect(signals[0].aborted).toBe(true)
  // page.changed must not re-scan the old DOM even when a trigger still exists before morph.
  await Promise.resolve()
  expect(signals.length).toBe(1)

  activeTrigger = new FakeElement('div', {
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/auth/passkey/start',
    'data-kxed-passkey-finish': '/auth/passkey/finish',
  })
  hooks.emit('morph.updated', {})
  await vi.waitFor(() => expect(signals.length).toBe(2))
  expect(signals[1].aborted).toBe(false)

  dispose()
  expect(signals[1].aborted).toBe(true)
})
