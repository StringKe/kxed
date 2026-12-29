import { afterEach, expect, it, vi } from 'vite-plus/test'
import { createPasskeyEnv, fakeCredential, FakeElement, type PasskeyRequestInit } from '#tests/passkey-harness'
import { defined } from '#tests/defined'

// body 记解析后的 JSON。
type Call = Omit<PasskeyRequestInit, 'body'> & { url: string; body: { credential?: { id: string } } }

afterEach(() => {
  vi.resetModules()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

function loginPage() {
  const button = new FakeElement('button', {
    'data-kxed-passkey-login': '',
    'data-kxed-passkey-conditional': '',
    'data-kxed-passkey-start': '/passkey/start',
    'data-kxed-passkey-finish': '/passkey/finish',
    'data-kxed-passkey-csrf': 'token',
  })
  const calls: Call[] = []
  const env = createPasskeyEnv({
    conditionalAvailable: true,
    selectors: { '[data-kxed-passkey-conditional]': button },
    fetchImpl: async (url, init) => {
      calls.push({ url, ...init, body: JSON.parse(init.body) as Call['body'] })
      return { ok: true, text: async () => JSON.stringify(url.endsWith('/start') ? { publicKey: { challenge: 'AQI' } } : { redirect: '/admin' }) }
    },
  })
  const click = () => defined(env.listeners.get('click'), 'click 监听')({ target: button, preventDefault() {} })
  return { ...env, click, calls, button }
}

it('静态登录页重复加载脚本时，条件式与点击触发的 passkey 登录各只执行一次，取消后可以重试', async () => {
  const { assignedUrls, calls, fakeDocument, credentials, click, button, reportedErrors } = loginPage()
  const added = vi.spyOn(fakeDocument, 'addEventListener')
  credentials.get
    .mockImplementationOnce(({ signal }) => new Promise((_, reject) => defined(signal, 'signal').addEventListener('abort', () => reject(new DOMException('cancel', 'AbortError')))))
    .mockRejectedValueOnce(new DOMException('cancel', 'NotAllowedError'))
    .mockResolvedValueOnce(fakeCredential('cred'))

  await import('../../src/entries/passkey')
  vi.resetModules()
  await import('../../src/entries/passkey')
  await vi.waitFor(() => expect(credentials.get.mock.calls.length).toBe(1))
  expect(credentials.get.mock.calls[0]?.[0].mediation).toBe('conditional')
  expect(added.mock.calls.filter(([event]) => event === 'click').length).toBe(1)
  expect(window.__kxedPending?.length ?? 0).toBe(0)
  click()
  expect(calls[0]?.signal?.aborted).toBe(true)
  await vi.waitFor(() => expect(button.disabled).toBe(false))
  expect(assignedUrls.length).toBe(0)
  click()
  await vi.waitFor(() => expect(assignedUrls).toStrictEqual(['/admin']))
  expect(calls.map((call) => call.url)).toStrictEqual(['/passkey/start', '/passkey/start', '/passkey/start', '/passkey/finish'])
  expect(calls.every((call) => call.headers['X-CSRF-Token'] === 'token' && call.credentials === 'same-origin')).toBeTruthy()
  expect(calls.at(-1)?.body.credential?.id).toBe('cred')
  expect(reportedErrors).toStrictEqual([])
})

it('条件式登录是否可用还没查明时点击登录，之后不再发起条件式请求', async () => {
  const { calls, fakeDocument, listeners, click, credentials, button } = loginPage()
  Object.assign(fakeDocument, { readyState: 'loading' })
  const check = Promise.withResolvers<boolean>()
  vi.spyOn(PublicKeyCredential, 'isConditionalMediationAvailable').mockReturnValue(check.promise)
  credentials.get.mockResolvedValue(null)
  await import('../../src/entries/passkey')
  defined(listeners.get('DOMContentLoaded'), 'DOMContentLoaded 监听')({})
  click()
  check.resolve(true)
  await vi.waitFor(() => expect(button.disabled).toBe(false))
  expect(calls.map((call) => call.url)).toStrictEqual(['/passkey/start'])
  expect(credentials.get.mock.calls.length).toBe(1)
  expect(defined(credentials.get.mock.calls[0], '第一次 get')[0].mediation).toBe(undefined)
})
