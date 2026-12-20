import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const doc = (text) => JSON.stringify({ type: 'doc', content: [{ type: 'paragraph', content: [{ type: 'text', text }] }] })

// 三种非 live hidden 载体走同一条路：JSON 文档、标签、可搜索多选。edited 是载体文本，sent 是随动作送出的值。
const CARRIERS = [
  { shape: 'json', initial: doc('one'), edited: doc('two'), sent: JSON.parse(doc('two')), later: doc('three'), laterSent: JSON.parse(doc('three')), replaced: doc('server') },
  { shape: 'tags', initial: 'a', edited: 'a,b', sent: ['a', 'b'], later: 'a,b,c', laterSent: ['a', 'b', 'c'], replaced: 'z' },
  { shape: 'array', initial: '1', edited: '1,2', sent: ['1', '2'], later: '1,2,3', laterSent: ['1', '2', '3'], replaced: '9' },
]

async function carrierPage({ shape, initial }) {
  const render = (value, revision) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form>
      <input id="carrier" type="hidden" data-livecell-bind="field:body" data-livecell-value="${shape}" value="${value.replaceAll('"', '&quot;')}">
      <button id="save" type="button" data-livecell-click="save">保存</button>
    </form></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${render(initial, 0)}</main>`
  const capabilities = { protocol: 1, transport: ['post'] }
  const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  const { page } = opened
  let arrival = Promise.withResolvers()
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    arrival.resolve(route)
  })
  let revision = 0
  const edit = (text) =>
    page.evaluate((value) => {
      const carrier = document.getElementById('carrier')
      carrier.value = value
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    }, text)
  const sent = async () => {
    const route = await arrival.promise
    arrival = Promise.withResolvers()
    const request = route.request().postDataJSON()
    const reply = async (value, { effects = [], error } = {}) => {
      revision += 1
      await route.fulfill({ json: { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], error, effects: [{ kind: 'morph', target: 'p', html: render(value, revision) }, ...effects] } })
      await page.locator(`[data-reply="${revision}"]`).waitFor()
      await page.locator('#save[data-kxed-busy="false"]').waitFor()
    }
    return { updates: request.updates, reply }
  }
  return { ...opened, edit, sent, save: () => page.click('#save'), value: () => page.inputValue('#carrier') }
}

for (const carrier of CARRIERS) {
  test.each([
    ['clears', ''],
    ['replaces', carrier.replaced],
  ])(`a delivered ${carrier.shape} carrier takes the value the action %s in the same response`, async (_, rendered) => {
    const { failures, close, edit, sent, save, value } = await carrierPage(carrier)
    try {
      await edit(carrier.edited)
      await save()
      const first = await sent()
      assert.deepEqual(first.updates, [{ path: 'field:body', value: carrier.sent }])
      await first.reply(rendered)
      assert.equal(await value(), rendered)

      await save()
      const second = await sent()
      assert.deepEqual(second.updates, [], 'the value belongs to the server now and is not sent back')
      await second.reply(rendered)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })

  test(`a ${carrier.shape} carrier edited while the action is in flight keeps the edit and sends it next`, async () => {
    const { failures, close, edit, sent, save, value } = await carrierPage(carrier)
    try {
      await edit(carrier.edited)
      await save()
      const first = await sent()
      await edit(carrier.later)
      await first.reply('')
      assert.equal(await value(), carrier.later)

      await save()
      const second = await sent()
      assert.deepEqual(second.updates, [{ path: 'field:body', value: carrier.laterSent }])
      await second.reply('')
      assert.equal(await value(), '')
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

test.each([
  ['validation errors', { effects: [{ kind: 'validation', errors: { body: ['too short'] } }] }],
  ['a command error', { error: { code: 'component_error', message: 'rejected', operation_index: 1, target: 'save' } }],
])('a response carrying %s leaves the submitted carrier as the user wrote it', async (_, failure) => {
  const [json] = CARRIERS
  const { close, edit, sent, save, value } = await carrierPage(json)
  try {
    await edit(json.edited)
    await save()
    const first = await sent()
    await first.reply(json.initial, failure)
    assert.equal(await value(), json.edited)
  } finally {
    await close()
  }
})
