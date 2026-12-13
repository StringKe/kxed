import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { bytesFrom, createPasskeyEnv, FakeElement } from './passkey-harness.mjs'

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
  const calls = []
  const env = createPasskeyEnv({
    conditionalAvailable: true,
    selectors: { '[data-kxed-passkey-conditional]': button },
    fetchImpl: async (url, init) => {
      calls.push({ url, ...init, body: JSON.parse(init.body) })
      return { ok: true, text: async () => JSON.stringify(url.endsWith('/start') ? { publicKey: { challenge: 'AQI' } } : { redirect: '/admin' }) }
    },
  })
  const click = () => env.listeners.get('click')({ target: button, preventDefault() {} })
  return { ...env, click, calls, button }
}

test('a static login page runs conditional and explicit passkey login once even with duplicate scripts, and allows retry after cancellation', async () => {
  const { assignedUrls, calls, fakeDocument, credentials, click, button, reportedErrors } = loginPage()
  const added = vi.spyOn(fakeDocument, 'addEventListener')
  credentials.get
    .mockImplementationOnce(({ signal }) => new Promise((_, reject) => signal.addEventListener('abort', () => reject(new DOMException('cancel', 'AbortError')))))
    .mockRejectedValueOnce(new DOMException('cancel', 'NotAllowedError'))
    .mockResolvedValueOnce({
      id: 'cred',
      rawId: bytesFrom([1]),
      type: 'public-key',
      response: { authenticatorData: bytesFrom([2]), clientDataJSON: bytesFrom([3]), signature: bytesFrom([4]), userHandle: null },
      getClientExtensionResults: () => ({}),
    })

  await import('../bundles/passkey.ts')
  vi.resetModules()
  await import('../bundles/passkey.ts')
  await vi.waitFor(() => assert.equal(credentials.get.mock.calls.length, 1))
  assert.equal(credentials.get.mock.calls[0][0].mediation, 'conditional')
  assert.equal(added.mock.calls.filter(([event]) => event === 'click').length, 1)
  assert.equal(window.__kxedPending?.length ?? 0, 0)
  click()
  assert.equal(calls[0].signal.aborted, true)
  await vi.waitFor(() => assert.equal(button.disabled, false))
  assert.equal(assignedUrls.length, 0)
  click()
  await vi.waitFor(() => assert.deepEqual(assignedUrls, ['/admin']))
  assert.deepEqual(
    calls.map((call) => call.url),
    ['/passkey/start', '/passkey/start', '/passkey/start', '/passkey/finish'],
  )
  assert.ok(calls.every((call) => call.headers['X-CSRF-Token'] === 'token' && call.credentials === 'same-origin'))
  assert.equal(calls.at(-1).body.credential.id, 'cred')
  assert.deepEqual(reportedErrors, [])
})

test('an explicit click while conditional support is pending suppresses the late conditional challenge', async () => {
  const { calls, fakeDocument, listeners, click, credentials, button } = loginPage()
  fakeDocument.readyState = 'loading'
  const check = Promise.withResolvers()
  PublicKeyCredential.isConditionalMediationAvailable.mockReturnValue(check.promise)
  credentials.get.mockResolvedValue(null)
  await import('../bundles/passkey.ts')
  listeners.get('DOMContentLoaded')()
  click()
  check.resolve(true)
  await vi.waitFor(() => assert.equal(button.disabled, false))
  assert.deepEqual(
    calls.map((call) => call.url),
    ['/passkey/start'],
  )
  assert.equal(credentials.get.mock.calls.length, 1)
  assert.equal(credentials.get.mock.calls[0][0].mediation, undefined)
})
