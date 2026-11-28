import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run) {
  const effects = await bundle('browser/tests/support/effects-entry.mjs')
  const opened = await openPage(browser, body, {
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: effects } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const apply = (page, effects) => page.evaluate((list) => window.kxedApplyEffects(list), effects)
const keys = (page, name) => page.evaluate((stream) => Array.from(document.querySelector(`[data-kxed-stream="${stream}"]`).children, (item) => `${item.getAttribute('data-kxed-stream-key')}:${item.textContent}`), name)
const insert = (key, text, at = 'end', limit) => ({ kind: 'stream_insert', name: 'messages', key, html: `<li>${text}</li>`, at, ...(limit === undefined ? {} : { limit }) })

test('stream inserts place, replace in place, trim from the far end and delete by key', async () => {
  await within('<ul data-kxed-stream="messages"></ul>', async (page) => {
    await apply(page, [insert('a', 'A'), insert('b', 'B'), insert('c', 'C')])
    assert.deepEqual(await keys(page, 'messages'), ['a:A', 'b:B', 'c:C'])

    await apply(page, [insert('b', 'B2', 'start')])
    assert.deepEqual(await keys(page, 'messages'), ['a:A', 'b:B2', 'c:C'], 'an existing key is replaced where it stands')

    await apply(page, [insert('z', 'Z', 'start', 2)])
    assert.deepEqual(await keys(page, 'messages'), ['z:Z', 'a:A'], 'inserting at the start trims the end')

    await apply(page, [insert('y', 'Y', 'end', 2)])
    assert.deepEqual(await keys(page, 'messages'), ['a:A', 'y:Y'], 'inserting at the end trims the start')

    await apply(page, [
      { kind: 'stream_delete', name: 'messages', key: 'a' },
      { kind: 'stream_delete', name: 'absent', key: 'y' },
    ])
    assert.deepEqual(await keys(page, 'messages'), ['y:Y'])
  })
})

test('a page morph keeps streamed items and merges rendered ones by key without duplicates', async () => {
  const region = (items) => `<section id="lc-page" data-livecell-id="page"><h1>Chat</h1><ul data-kxed-stream="messages">${items}</ul></section>`
  await within(region('<li data-kxed-stream-key="seed">Seed</li>'), async (page) => {
    await apply(page, [insert('live', 'Live')])
    const rendered = region('<li data-kxed-stream-key="seed">Seed v2</li>')
    await apply(page, [{ kind: 'morph', target: 'page', html: rendered }])
    assert.deepEqual(await keys(page, 'messages'), ['seed:Seed v2', 'live:Live'])

    await apply(page, [{ kind: 'morph', target: 'page', html: rendered }, insert('next', 'Next')])
    assert.deepEqual(await keys(page, 'messages'), ['seed:Seed v2', 'live:Live', 'next:Next'], 'the insert after the morph lands on the merged list once')
  })
})

test('append_html frames append in order and the receipt morph that follows replaces them', async () => {
  const region = (lines) => `<section id="lc-page" data-livecell-id="page"><ol id="lc-log" data-livecell-id="log">${lines}</ol></section>`
  const lines = (page) => page.evaluate(() => Array.from(document.querySelectorAll('#lc-log li'), (line) => line.textContent))
  const append = (text) => ({ kind: 'append', target: 'log', html: `<li>${text}</li>` })
  await within(region('<li>start</li>'), async (page) => {
    for (const token of ['a', 'b', 'c']) await apply(page, [append(token)])
    assert.deepEqual(await lines(page), ['start', 'a', 'b', 'c'])

    await apply(page, [append('d'), { kind: 'morph', target: 'page', html: region('<li>start</li><li>abcd</li>') }])
    assert.deepEqual(await lines(page), ['start', 'abcd'], 'fragments carried on the receipt land before its page morph')
  })
})

test('a broken append or stream item is reported and the rest of the response still applies', async () => {
  const body = '<ol id="lc-log" data-livecell-id="log"></ol><ul data-kxed-stream="messages"></ul>'
  await within(body, async (page) => {
    const outcome = await page.evaluate(async () => {
      const errors = []
      window.addEventListener('livecell:error', (event) => errors.push(event.detail.message))
      const events = []
      window.addEventListener('after-broken', () => events.push('after-broken'))
      await window.kxedApplyEffects([
        { kind: 'append', target: 'absent', html: '<p>x</p>' },
        { kind: 'stream_insert', name: 'messages', key: 'bad', html: 'no element', at: 'end' },
        { kind: 'append', target: 'log', html: '<li>kept</li>' },
        { kind: 'stream_insert', name: 'messages', key: 'good', html: '<li>good</li>', at: 'end' },
        { kind: 'event', name: 'after-broken', payload: {} },
      ])
      return {
        errors,
        events,
        log: Array.from(document.querySelectorAll('#lc-log li'), (line) => line.textContent),
        messages: Array.from(document.querySelectorAll('[data-kxed-stream] > *'), (item) => item.getAttribute('data-kxed-stream-key')),
      }
    })
    assert.deepEqual(outcome, {
      errors: ['Missing append target absent', 'Stream item bad has no element'],
      events: ['after-broken'],
      log: ['kept'],
      messages: ['good'],
    })
  })
})
