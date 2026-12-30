import type { Page, Route } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const FIELD = 'field:$table.orders.'
// 与服务端输出同形的三种文本类输入：搜索框停顿后回传，栏内文本筛选失焦回传，草稿随动作送达。
const WIRES = {
  search: `type="search" data-livecell-model="${FIELD}search" data-livecell-events="input" data-livecell-debounce="100"`,
  name: `type="text" data-livecell-model="${FIELD}f_name" data-livecell-events="change"`,
  draft: `type="text" data-livecell-bind="${FIELD}draft_code"`,
  amount: `type="number" data-livecell-bind="${FIELD}draft_amount"`,
}
type Name = keyof typeof WIRES
const NAMES = Object.keys(WIRES) as Name[]
const pathOf = (name: Name) => /(?:model|bind)="([^"]+)"/.exec(WIRES[name])?.[1] ?? ''

const button = (action: string) => `<button id="${action}" type="button" data-livecell-click="$table.orders.$filters" data-livecell-params='["${action}"]'>${action}</button>`

// 按命令到达的顺序应用更新与动作，每条回一次整页；hold 为真时回执先扣住，release 再放行。
async function filterPage(run: (page: Page, server: { values: Map<string, string>; sent: WireMessage[]; hold(): void; release(): Promise<void> }) => Promise<void>) {
  const values = new Map<string, string>()
  const sent: WireMessage[] = []
  let revision = 0
  let held: Array<() => Promise<void>> | null = null
  const render = () => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}">
      ${NAMES.map((name) => `<input id="${name}" ${WIRES[name]} value="${values.get(pathOf(name)) ?? ''}">`).join('')}
      ${button('submit')}${button('clear')}${button('reset')}
    </div>`
  const capabilities = { protocol: 1, transport: ['post'] }
  const reply = async (route: Route) => {
    const request: WireMessage = route.request().postDataJSON()
    sent.push(request)
    for (const { path, value } of request.updates) values.set(path, String(value))
    if (/"(reset|clear)"/.test(JSON.stringify(request))) values.clear()
    revision += 1
    const json = { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], effects: [{ kind: 'morph', target: 'p', html: render() }] }
    if (held) held.push(() => route.fulfill({ json }))
    else await route.fulfill({ json })
  }
  await within(
    `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${render()}</main>`,
    async (page) => {
      await page.route('**/live', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: capabilities }) : reply(route)))
      await run(page, {
        values,
        sent,
        hold: () => (held = []),
        release: async () => {
          const waiting = held ?? []
          held = null
          for (const send of waiting) await send()
        },
      })
    },
    { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } },
  )
}

const settled = async (page: Page) => {
  await page.waitForFunction(() => !document.querySelector('[data-kxed-busy="true"]'))
}

it.each(['reset', 'clear'])('搜索框的词生效后点「重置」或别的清空动作，输入框清空，请求里不再带搜索词：%s', async (action) => {
  await filterPage(async (page, { values, sent }) => {
    await page.click('#search')
    await page.keyboard.type('ada')
    await expect.poll(() => values.get(pathOf('search'))).toBe('ada')
    await page.locator('[data-reply="1"]').waitFor()
    await settled(page)
    await page.click(`#${action}`)
    await page.locator('[data-reply="2"]').waitFor()
    await settled(page)
    expect(await page.inputValue('#search')).toBe('')
    expect(sent.at(-1)?.updates).toStrictEqual([])
    expect(await page.evaluate(() => document.activeElement?.id), '焦点留在按钮上').toBe(action)
  })
})

it.each(NAMES)('刚在 %s 里键入就点「重置」，输入框同样清空', async (name) => {
  await filterPage(async (page, { sent }) => {
    await page.click(`#${name}`)
    await page.keyboard.type('12')
    await page.click('#reset')
    await expect.poll(() => sent.some((message) => JSON.stringify(message).includes('"reset"'))).toBe(true)
    await settled(page)
    await expect.poll(() => page.inputValue(`#${name}`)).toBe('')
  })
})

it.each(['draft', 'amount'] as const)('%s 提交生效后点「重置」，输入框清空', async (name) => {
  await filterPage(async (page) => {
    await page.click(`#${name}`)
    await page.keyboard.type('12')
    await page.click('#submit')
    await page.locator('[data-reply="1"]').waitFor()
    await settled(page)
    expect(await page.inputValue(`#${name}`)).toBe('12')
    await page.click('#reset')
    await page.locator('[data-reply="2"]').waitFor()
    await settled(page)
    expect(await page.inputValue(`#${name}`)).toBe('')
  })
})

it('点「重置」后又在搜索框里键入，回执到达时保留新键入的字', async () => {
  await filterPage(async (page, server) => {
    await page.click('#search')
    await page.keyboard.type('ada')
    await page.locator('[data-reply="1"]').waitFor()
    await settled(page)
    server.hold()
    await page.click('#reset')
    await expect.poll(() => server.sent.length).toBe(2)
    await page.click('#search')
    await page.keyboard.type('x')
    await server.release()
    await page.locator('[data-reply="2"]').waitFor()
    expect(await page.inputValue('#search')).toBe('adax')
  })
})

it('正在搜索框里键入时来一次无关的局部更新，已键入的字不丢', async () => {
  await filterPage(async (page) => {
    await page.click('#search')
    await page.keyboard.type('ad')
    await page.evaluate(() => {
      const root = window.element('#lc-p')
      const html = root.outerHTML.replace('data-reply="0"', 'data-reply="pushed"')
      window.kxedHooks.morph('p', root, html)
    })
    await page.locator('[data-reply="pushed"]').waitFor()
    expect(await page.inputValue('#search')).toBe('ad')
  })
})
