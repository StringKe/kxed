import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { CommandPump } from '../../src/client/command-pump.ts'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

function bootWindow() {
  globalThis.CustomEvent = class {}
  globalThis.window = { addEventListener() {}, dispatchEvent: () => true, setTimeout: () => 1, clearTimeout() {} }
}

function command(kind, scope = 'detached') {
  return { scope, target: kind === 'remount' ? '/docs' : 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport: 'post' }
}

function harness(attach) {
  bootWindow()
  const sent = []
  const transports = { websocketReady: () => false, websocketSend() {}, post: (message) => sent.push(message), query() {}, replayPost() {}, cancelPost() {}, start() {}, stop() {}, websocketDegraded: () => false }
  const state = { page: 'detached', detached: true, read: () => true }
  const pump = new CommandPump(
    new KxedHooks(),
    transports,
    state,
    (item, id) => ({ ...item, event_id: id || 'e' + sent.length }),
    undefined,
    () => attach(state),
  )
  return { pump, sent, state }
}

test('the first command of a cacheable page waits for the mount and goes out under the new page', async () => {
  let mounts = 0
  const { pump, sent } = harness(async (state) => {
    mounts += 1
    state.page = 'live-page'
    state.detached = false
    return true
  })
  void pump.enqueue(command('event')).catch(() => undefined)
  await new Promise((resolve) => setTimeout(resolve))
  assert.equal(mounts, 1)
  assert.equal(sent.length, 1)
  assert.equal(sent[0].target, 'save')
  assert.equal(sent[0].scope, 'live-page')
})

test('a command is rejected and never sent when the cacheable page cannot be mounted', async () => {
  const { pump, sent } = harness(async () => false)
  await assert.rejects(pump.enqueue(command('event')), /could not be mounted/)
  assert.equal(sent.length, 0)
})

test('the mount request itself is not held back by the mount it performs', () => {
  let mounts = 0
  const { pump, sent } = harness(async () => {
    mounts += 1
    return true
  })
  void pump.enqueue(command('remount')).catch(() => undefined)
  assert.equal(mounts, 0)
  assert.equal(sent.length, 1)
})

test('detached navigation only assigns same-origin http or https URLs', async () => {
  const assigned = []
  const root = {
    isConnected: true,
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'detached',
      livecellPage: 'detached',
      livecellCsrf: 'detached',
      livecellRevision: '0',
      livecellDetached: '',
    },
  }
  globalThis.CustomEvent = class {}
  globalThis.document = {
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
    getElementById: () => root,
    addEventListener() {},
  }
  globalThis.window = {
    location: {
      href: 'https://app.example.test/docs/intro',
      origin: 'https://app.example.test',
      assign: (url) => assigned.push(url),
    },
    addEventListener() {},
    dispatchEvent: () => true,
    setTimeout: () => 1,
    clearTimeout() {},
  }
  const session = new PageSession(new KxedHooks())
  assert.equal(root.dataset.livecellDetached, '')
  for (const unsafe of ['javascript:alert(1)', 'data:text/html,<script>alert(1)</script>', 'https://evil.example.test/phish', '//evil.example.test/phish', 'http://app.example.test/downgrade', 'http://[::1']) {
    await assert.rejects(session.navigate(unsafe), /Unsafe Livecell navigation URL/, unsafe)
  }
  assert.deepEqual(assigned, [])

  void session.navigate('/docs/next?tab=api')
  void session.navigate('https://app.example.test/pricing')
  assert.deepEqual(assigned, ['https://app.example.test/docs/next?tab=api', 'https://app.example.test/pricing'])
})
