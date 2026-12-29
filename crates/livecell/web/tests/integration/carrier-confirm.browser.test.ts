import type { Browser, Route } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

// 三种非 live hidden 载体走同一条路：文本、标签、可搜索多选。edited 是载体文本，sent 是随动作送出的值。
const CARRIERS = [
  { shape: 'text', initial: '<p>one</p>', edited: '<p>two</p>', sent: '<p>two</p>', later: '<p>three</p>', laterSent: '<p>three</p>', replaced: '<p>server</p>' },
  { shape: 'tags', initial: 'a', edited: 'a,b', sent: ['a', 'b'], later: 'a,b,c', laterSent: ['a', 'b', 'c'], replaced: 'z' },
  { shape: 'array', initial: '1', edited: '1,2', sent: ['1', '2'], later: '1,2,3', laterSent: ['1', '2', '3'], replaced: '9' },
]

interface Failure {
  effects?: object[]
  error?: object
}

async function carrierPage({ shape, initial }: { shape: string; initial: string }) {
  const render = (value: string, revision: number) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form>
      <input id="carrier" type="hidden" data-livecell-bind="field:body"${shape === 'text' ? '' : ` data-livecell-value="${shape}"`} value="${value}">
      <button id="save" type="button" data-livecell-click="save">保存</button>
    </form></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${render(initial, 0)}</main>`
  const capabilities = { protocol: 1, transport: ['post'] }
  const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  const { page } = opened
  let arrival = Promise.withResolvers<Route>()
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    return arrival.resolve(route)
  })
  let revision = 0
  const edit = (text: string) =>
    page.evaluate((value) => {
      const carrier = window.element<HTMLInputElement>('#carrier')
      carrier.value = value
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    }, text)
  const sent = async () => {
    const route = await arrival.promise
    arrival = Promise.withResolvers<Route>()
    const request: WireMessage = route.request().postDataJSON()
    const reply = async (value: string, { effects = [], error }: Failure = {}) => {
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
  it.each([
    ['清空', ''],
    ['替换', carrier.replaced],
  ])(`${carrier.shape} 载体提交后，动作在同一响应里%s值时载体跟着取新值`, async (_, rendered) => {
    const { failures, close, edit, sent, save, value } = await carrierPage(carrier)
    try {
      await edit(carrier.edited)
      await save()
      const first = await sent()
      expect(first.updates).toStrictEqual([{ path: 'field:body', value: carrier.sent }])
      await first.reply(rendered)
      expect(await value()).toBe(rendered)

      await save()
      const second = await sent()
      expect(second.updates, '值已归服务端所有，不再回传').toStrictEqual([])
      await second.reply(rendered)
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })

  it(`动作在途中修改 ${carrier.shape} 载体时保留改动，并在下一次提交送出`, async () => {
    const { failures, close, edit, sent, save, value } = await carrierPage(carrier)
    try {
      await edit(carrier.edited)
      await save()
      const first = await sent()
      await edit(carrier.later)
      await first.reply('')
      expect(await value()).toBe(carrier.later)

      await save()
      const second = await sent()
      expect(second.updates).toStrictEqual([{ path: 'field:body', value: carrier.laterSent }])
      await second.reply('')
      expect(await value()).toBe('')
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })
}

it.each([
  ['校验错误', { effects: [{ kind: 'validation', errors: { body: ['too short'] } }] }],
  ['命令错误', { error: { code: 'component_error', message: 'rejected', operation_index: 1, target: 'save' } }],
])('响应带%s时，已提交的载体保持用户写的值', async (_, failure) => {
  const [text] = CARRIERS
  const { close, edit, sent, save, value } = await carrierPage(text)
  try {
    await edit(text.edited)
    await save()
    const first = await sent()
    await first.reply(text.initial, failure)
    expect(await value()).toBe(text.edited)
  } finally {
    await close()
  }
})
