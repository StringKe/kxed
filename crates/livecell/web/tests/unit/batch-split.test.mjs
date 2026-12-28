import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { batchBytes, batchLimits, splitBatch } from '../../src/dom/batch-split.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

test('splitBatch fills each message up to the limits, keeps the order and leaves a fitting batch alone', () => {
  const updates = Array.from({ length: 9 }, (_, index) => ({ path: `field:f${index}`, value: '长"'.repeat(index * 3) }))
  const whole = { operations: 10, requestBytes: batchBytes(updates, [1], { a: 1 }) }
  assert.deepEqual(splitBatch(updates, [1], { a: 1 }, whole), [updates])
  for (const limits of [
    { ...whole, requestBytes: whole.requestBytes - 1 },
    { ...whole, operations: 9 },
    { ...whole, operations: 2 },
    { operations: 128, requestBytes: 240 },
  ]) {
    const batches = splitBatch(updates, [1], { a: 1 }, limits)
    assert.deepEqual(batches.flat(), updates)
    assert.deepEqual(batches.at(-1), [])
    for (const [index, batch] of batches.slice(0, -1).entries()) {
      assert.ok(batch.length > 0 && batch.length <= limits.operations && batchBytes(batch) <= limits.requestBytes)
      const following = batches[index + 1][0]
      if (following) assert.ok(batch.length === limits.operations || batchBytes([...batch, following]) > limits.requestBytes, 'a batch ends only when the next update does not fit')
    }
  }
})

test('splitBatch sends interface state ahead of form values, so an early render keeps the open drawer open', () => {
  const title = { path: 'field:title', value: 'a' }
  const body = { path: 'field:body', value: 'b' }
  const drawer = { path: 'field:$drawer.edit', value: true }
  assert.deepEqual(splitBatch([title, body, drawer], [], {}, { operations: 2, requestBytes: 1024 }), [[drawer, title], [body], []])
})

test('splitBatch refuses when one update or the action itself cannot fit a message', () => {
  const small = { path: 'field:a', value: 'a' }
  const large = { path: 'field:b', value: 'b'.repeat(300) }
  const limits = { operations: 128, requestBytes: 256 }
  assert.equal(splitBatch([small, large], [], {}, limits), null)
  assert.equal(splitBatch([small], ['p'.repeat(300)], {}, limits), null)
  assert.equal(splitBatch([], [], { note: 'm'.repeat(300) }, limits), null)
})

test('a 60 KiB value fits one message under the default limit, and a lowered limit still leaves room for the envelope', () => {
  const body = { path: 'field:body', value: 'b'.repeat(60 * 1024) }
  assert.deepEqual(splitBatch([body], [], {}, batchLimits()), [[body]])
  assert.deepEqual(batchLimits(8, 4096), { operations: 8, requestBytes: 3072 })
})

async function splitPage(requestBytes = 65_536) {
  const rows = (values, revision) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form>
      ${['a', 'b', 'c'].map((name) => `<input id="${name}" type="hidden" data-livecell-bind="field:${name}" value="${values[name] ?? ''}">`).join('')}
      <button id="save" type="button" data-livecell-click="save">保存</button>
    </form></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${rows({}, 0)}</main>`
  const capabilities = { protocol: 1, transport: ['post'], limits: { operations: 2, request_bytes: requestBytes, store_bytes: 262_144 } }
  const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  const { page } = opened
  const requests = []
  let arrival = Promise.withResolvers()
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    requests.push(route.request().postDataJSON())
    arrival.resolve(route)
  })
  let revision = 0
  const take = async () => {
    const route = await arrival.promise
    arrival = Promise.withResolvers()
    const request = requests.at(-1)
    const respond = (extra) => route.fulfill({ json: { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], effects: [], ...extra } })
    return {
      request,
      render: async (values, ...effects) => {
        revision += 1
        await respond({ effects: [{ kind: 'morph', target: 'p', html: rows(values, revision) }, ...effects] })
        await page.locator(`[data-reply="${revision}"]`).waitFor()
      },
      fail: () => respond({ error: { code: 'component_error', message: 'rejected', operation_index: 0, target: 'a' } }),
    }
  }
  const edit = (name, value) =>
    page.evaluate(
      ([id, text]) => {
        const carrier = document.getElementById(id)
        carrier.value = text
        carrier.dispatchEvent(new Event('input', { bubbles: true }))
      },
      [name, value],
    )
  const save = () => page.evaluate(() => document.getElementById('save').click())
  const values = () => page.evaluate(() => Object.fromEntries(['a', 'b', 'c'].map((id) => [id, document.getElementById(id).value])))
  const idle = () => page.locator('#save[data-kxed-busy="false"]').waitFor()
  return { ...opened, requests, take, edit, save, values, idle }
}

test('an oversized action sends its updates first, message by message, and the action last', async () => {
  const { page, requests, take, edit, save, values, idle, failures, close } = await splitPage()
  try {
    await edit('a', '1')
    await edit('b', '2')
    await page.evaluate(() => window.$kxed.fields.set('c', '3'))
    await save()

    const first = await take()
    assert.deepEqual(first.request.updates, [
      { path: 'field:a', value: '1' },
      { path: 'field:b', value: '2' },
    ])
    assert.deepEqual(first.request.calls, [])
    await first.render({ a: '1', b: '2' })

    const second = await take()
    assert.equal((await values()).c, '3', 'a value still waiting its turn survives the render of an earlier message')
    assert.deepEqual(second.request.updates, [{ path: 'field:c', value: '3' }])
    assert.deepEqual(second.request.calls, [])
    await second.render({ a: '1', b: '2', c: '3' })

    const action = await take()
    assert.equal(await page.getAttribute('#save', 'data-kxed-busy'), 'true')
    assert.deepEqual(action.request.updates, [])
    assert.deepEqual(
      action.request.calls.map((call) => call.method),
      ['save'],
    )
    await action.render({})
    await idle()
    assert.deepEqual(await values(), { a: '', b: '', c: '' }, 'values cleared by the action land with its own response')
    assert.deepEqual(
      requests.map((request) => request.revision),
      [0, 1, 2],
    )
    assert.equal(new Set(requests.map((request) => request.event_id)).size, 3)
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('the action is not sent when a message ahead of it fails, and the next attempt sends everything again', async () => {
  const { page, requests, take, edit, save, values, idle, close } = await splitPage()
  try {
    for (const [name, value] of [
      ['a', '1'],
      ['b', '2'],
      ['c', '3'],
    ])
      await edit(name, value)
    await save()
    await (await take()).fail()
    await idle()
    await nextFrame(page)
    assert.equal(requests.length, 1)
    assert.deepEqual(await values(), { a: '1', b: '2', c: '3' })

    await save()
    const retried = await take()
    assert.deepEqual(retried.request.updates, requests[0].updates)
    assert.deepEqual(retried.request.calls, [])
  } finally {
    await close()
  }
})

test('validation errors ahead of the action stop it, and the next attempt sends only what was not delivered', async () => {
  const { page, requests, take, edit, save, values, idle, failures, close } = await splitPage()
  try {
    for (const [name, value] of [
      ['a', '1'],
      ['b', '2'],
      ['c', '3'],
    ])
      await edit(name, value)
    await save()
    await (await take()).render({ a: '1', b: '2' }, { kind: 'validation', errors: { a: ['too short'] } })
    await idle()
    await nextFrame(page)
    assert.equal(requests.length, 1)
    assert.equal(await page.locator('#lc-livecell-command-failed').count(), 0)
    assert.deepEqual(await values(), { a: '1', b: '2', c: '3' })

    await save()
    const retried = await take()
    assert.deepEqual(retried.request.updates, [{ path: 'field:c', value: '3' }])
    assert.deepEqual(
      retried.request.calls.map((call) => call.method),
      ['save'],
    )
    await retried.render({})
    await idle()
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('nothing is sent when a single field cannot fit a message', async () => {
  const { page, requests, edit, save, values, close } = await splitPage(400)
  try {
    const long = 'x'.repeat(400)
    await edit('a', '1')
    await edit('b', long)
    await save()
    await page.getByRole('alertdialog').waitFor()
    await nextFrame(page)
    assert.equal(requests.length, 0)
    assert.deepEqual(await values(), { a: '1', b: long, c: '' })
  } finally {
    await close()
  }
})
