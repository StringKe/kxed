import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { batchBytes, batchLimits, splitBatch } from '../batch-split'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { WireMessage } from '#runtime/protocol/index'
import type { Browser, Route } from 'playwright-core'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

it('splitBatch 按上限填满每条消息并保持顺序，本来放得下的批次不拆', () => {
  const updates = Array.from({ length: 9 }, (_, index) => ({ path: `field:f${index}`, value: '长"'.repeat(index * 3) }))
  const whole = { operations: 10, requestBytes: batchBytes(updates, [1], { a: 1 }) }
  expect(splitBatch(updates, [1], { a: 1 }, whole)).toStrictEqual([updates])
  for (const limits of [
    { ...whole, requestBytes: whole.requestBytes - 1 },
    { ...whole, operations: 9 },
    { ...whole, operations: 2 },
    { operations: 128, requestBytes: 240 },
  ]) {
    const batches = defined(splitBatch(updates, [1], { a: 1 }, limits), '分批结果')
    expect(batches.flat()).toStrictEqual(updates)
    expect(batches.at(-1)).toStrictEqual([])
    for (const [index, batch] of batches.slice(0, -1).entries()) {
      expect(batch.length > 0 && batch.length <= limits.operations && batchBytes(batch) <= limits.requestBytes).toBeTruthy()
      const following = defined(batches[index + 1], '下一批')[0]
      if (following) expect(batch.length === limits.operations || batchBytes([...batch, following]) > limits.requestBytes, '只有下一条更新放不下时批次才结束').toBeTruthy()
    }
  }
})

it('splitBatch 先发界面状态再发表单值，前面消息的渲染不会关掉打开的抽屉', () => {
  const title = { path: 'field:title', value: 'a' }
  const body = { path: 'field:body', value: 'b' }
  const drawer = { path: 'field:$drawer.edit', value: true }
  expect(splitBatch([title, body, drawer], [], {}, { operations: 2, requestBytes: 1024 })).toStrictEqual([[drawer, title], [body], []])
})

it('单条更新或动作本身放不进一条消息时 splitBatch 返回 null', () => {
  const small = { path: 'field:a', value: 'a' }
  const large = { path: 'field:b', value: 'b'.repeat(300) }
  const limits = { operations: 128, requestBytes: 256 }
  expect(splitBatch([small, large], [], {}, limits)).toBe(null)
  expect(splitBatch([small], ['p'.repeat(300)], {}, limits)).toBe(null)
  expect(splitBatch([], [], { note: 'm'.repeat(300) }, limits)).toBe(null)
})

it('默认上限下 60 KiB 的值放得进一条消息，调低上限后仍给信封留出空间', () => {
  const body = { path: 'field:body', value: 'b'.repeat(60 * 1024) }
  expect(splitBatch([body], [], {}, batchLimits())).toStrictEqual([[body]])
  expect(batchLimits(8, 4096)).toStrictEqual({ operations: 8, requestBytes: 3072 })
})

async function splitPage(requestBytes = 65_536) {
  const rows = (values: Record<string, string>, revision: number) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form>
      ${['a', 'b', 'c'].map((name) => `<input id="${name}" type="hidden" data-livecell-bind="field:${name}" value="${values[name] ?? ''}">`).join('')}
      <button id="save" type="button" data-livecell-click="save">保存</button>
    </form></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${rows({}, 0)}</main>`
  const capabilities = { protocol: 1, transport: ['post'], limits: { operations: 2, request_bytes: requestBytes, store_bytes: 262_144 } }
  const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  const { page } = opened
  const requests: WireMessage[] = []
  let arrival = Promise.withResolvers<Route>()
  await page.route('**/live', async (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    requests.push(route.request().postDataJSON())
    arrival.resolve(route)
  })
  let revision = 0
  const take = async () => {
    const route = await arrival.promise
    arrival = Promise.withResolvers<Route>()
    const request = defined(requests.at(-1), '刚收到的请求')
    const respond = (extra: object) => route.fulfill({ json: { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], effects: [], ...extra } })
    return {
      request,
      render: async (values: Record<string, string>, ...effects: object[]) => {
        revision += 1
        await respond({ effects: [{ kind: 'morph', target: 'p', html: rows(values, revision) }, ...effects] })
        await page.locator(`[data-reply="${revision}"]`).waitFor()
      },
      fail: () => respond({ error: { code: 'component_error', message: 'rejected', operation_index: 0, target: 'a' } }),
    }
  }
  const edit = (name: string, value: string) =>
    page.evaluate(
      ([id, text]) => {
        const carrier = window.element<HTMLInputElement>(`#${id}`)
        carrier.value = text
        carrier.dispatchEvent(new Event('input', { bubbles: true }))
      },
      [name, value] as const,
    )
  const save = () => page.evaluate(() => window.element('#save').click())
  const values = () => page.evaluate(() => Object.fromEntries(['a', 'b', 'c'].map((id) => [id, window.element<HTMLInputElement>(`#${id}`).value])))
  const idle = () => page.locator('#save[data-kxed-busy="false"]').waitFor()
  return { ...opened, requests, take, edit, save, values, idle }
}

it('超限的动作先逐条消息发送字段更新，最后才发动作', async () => {
  const { page, requests, take, edit, save, values, idle, failures, close } = await splitPage()
  try {
    await edit('a', '1')
    await edit('b', '2')
    await page.evaluate(() => window.$kxed.fields.set('c', '3'))
    await save()

    const first = await take()
    expect(first.request.updates).toStrictEqual([
      { path: 'field:a', value: '1' },
      { path: 'field:b', value: '2' },
    ])
    expect(first.request.calls).toStrictEqual([])
    await first.render({ a: '1', b: '2' })

    const second = await take()
    expect((await values()).c, '还在排队的值不被前一条消息的渲染覆盖').toBe('3')
    expect(second.request.updates).toStrictEqual([{ path: 'field:c', value: '3' }])
    expect(second.request.calls).toStrictEqual([])
    await second.render({ a: '1', b: '2', c: '3' })

    const action = await take()
    expect(await page.getAttribute('#save', 'data-kxed-busy')).toBe('true')
    expect(action.request.updates).toStrictEqual([])
    expect(action.request.calls.map((call) => call.method)).toStrictEqual(['save'])
    await action.render({})
    await idle()
    expect(await values(), '动作清空的值随动作自己的响应生效').toStrictEqual({ a: '', b: '', c: '' })
    expect(requests.map((request) => request.revision)).toStrictEqual([0, 1, 2])
    expect(new Set(requests.map((request) => request.event_id)).size).toBe(3)
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('动作前面的某条消息失败时不发动作，下次尝试全部重发', async () => {
  const { page, requests, take, edit, save, values, idle, close } = await splitPage()
  try {
    for (const [name, value] of [
      ['a', '1'],
      ['b', '2'],
      ['c', '3'],
    ] as const)
      await edit(name, value)
    await save()
    await (await take()).fail()
    await idle()
    await nextFrame(page)
    expect(requests.length).toBe(1)
    expect(await values()).toStrictEqual({ a: '1', b: '2', c: '3' })

    await save()
    const retried = await take()
    expect(retried.request.updates).toStrictEqual(defined(requests[0], '首条请求').updates)
    expect(retried.request.calls).toStrictEqual([])
  } finally {
    await close()
  }
})

it('动作前面的消息返回校验错误时不发动作，下次尝试只发未送达的部分', async () => {
  const { page, requests, take, edit, save, values, idle, failures, close } = await splitPage()
  try {
    for (const [name, value] of [
      ['a', '1'],
      ['b', '2'],
      ['c', '3'],
    ] as const)
      await edit(name, value)
    await save()
    await (await take()).render({ a: '1', b: '2' }, { kind: 'validation', errors: { a: ['too short'] } })
    await idle()
    await nextFrame(page)
    expect(requests.length).toBe(1)
    expect(await page.locator('#lc-livecell-command-failed').count()).toBe(0)
    expect(await values()).toStrictEqual({ a: '1', b: '2', c: '3' })

    await save()
    const retried = await take()
    expect(retried.request.updates).toStrictEqual([{ path: 'field:c', value: '3' }])
    expect(retried.request.calls.map((call) => call.method)).toStrictEqual(['save'])
    await retried.render({})
    await idle()
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('单个字段放不进一条消息时什么都不发', async () => {
  const { page, requests, edit, save, values, close } = await splitPage(400)
  try {
    const long = 'x'.repeat(400)
    await edit('a', '1')
    await edit('b', long)
    await save()
    await page.getByRole('alertdialog').waitFor()
    await nextFrame(page)
    expect(requests.length).toBe(0)
    expect(await values()).toStrictEqual({ a: '1', b: long, c: '' })
  } finally {
    await close()
  }
})
