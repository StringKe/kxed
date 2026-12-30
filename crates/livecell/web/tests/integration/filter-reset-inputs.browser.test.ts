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

interface Server {
  values: Map<string, string>
  sent: WireMessage[]
  hold(): void
  release(): Promise<void>
  /** 之后的命令一律回错误，不应用。 */
  reject(): void
  /** 之后的回执不带界面更新：服务端算出的界面与上次相同时就是这样。 */
  unchanged(): void
}

// 按命令到达的顺序应用更新与动作，每条回一次整页；hold 之后回执先扣住，release 再放行。
async function filterPage(run: (page: Page, server: Server) => Promise<void>, initial: Partial<Record<Name, string>> = {}) {
  const values = new Map(NAMES.filter((name) => initial[name] !== undefined).map((name) => [pathOf(name), initial[name] ?? '']))
  const sent: WireMessage[] = []
  let revision = 0
  let mode: 'apply' | 'reject' | 'unchanged' = 'apply'
  let held: Array<() => Promise<void>> | null = null
  const render = () => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}">
      ${NAMES.map((name) => `<input id="${name}" ${WIRES[name]} value="${values.get(pathOf(name)) ?? ''}">`).join('')}
      ${button('submit')}${button('clear')}${button('reset')}
    </div>`
  const capabilities = { protocol: 1, transport: ['post'] }
  const reply = async (route: Route) => {
    const request: WireMessage = route.request().postDataJSON()
    sent.push(request)
    if (mode === 'apply') {
      for (const { path, value } of request.updates) values.set(path, String(value))
      if (/"(reset|clear)"/.test(JSON.stringify(request))) values.clear()
      revision += 1
    }
    const effects = mode === 'apply' ? [{ kind: 'morph', target: 'p', html: render() }] : []
    const error = mode === 'reject' ? { error: { code: 'component_error', message: 'rejected', operation_index: 0, target: '' } } : {}
    const json = { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], effects, ...error }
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
        reject: () => (mode = 'reject'),
        unchanged: () => (mode = 'unchanged'),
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

// 点「重置」并扣住回执，请求已送达服务端。
async function resetHeld(page: Page, server: Server) {
  const before = server.sent.length
  server.hold()
  await page.click('#reset')
  await expect.poll(() => server.sent.length).toBe(before + 1)
}

it('点「重置」当下就清空文本类输入，紧接着键入只剩新词，回执到达时保留', async () => {
  await filterPage(
    async (page, server) => {
      await resetHeld(page, server)
      expect(await Promise.all(NAMES.map((name) => page.inputValue(`#${name}`)))).toStrictEqual(['', '', '', ''])
      await page.click('#search')
      await page.keyboard.type('x')
      await server.release()
      await page.locator('[data-reply="1"]').waitFor()
      expect(await page.inputValue('#search')).toBe('x')
      await expect.poll(() => server.values.get(pathOf('search')), { message: '新词照常送达' }).toBe('x')
    },
    { search: 'ada', name: 'bob', draft: 'c1', amount: '12' },
  )
})

it('点「重置」后只把焦点放回搜索框、还没键入，回执到达后旧词不回来', async () => {
  await filterPage(
    async (page, server) => {
      await resetHeld(page, server)
      await page.click('#search')
      await server.release()
      await page.locator('[data-reply="1"]').waitFor()
      await settled(page)
      expect(await page.inputValue('#search')).toBe('')
      await page.keyboard.type('x')
      expect(await page.inputValue('#search')).toBe('x')
    },
    { search: 'ada' },
  )
})

it('刚键入还没送出的词随「重置」送出，送出的是原值，请求失败时还原', async () => {
  await filterPage(async (page, server) => {
    await page.click('#draft')
    await page.keyboard.type('ada')
    server.reject()
    await resetHeld(page, server)
    expect(server.sent.at(-1)?.updates).toStrictEqual([{ path: pathOf('draft'), value: 'ada' }])
    expect(await page.inputValue('#draft')).toBe('')
    await server.release()
    await expect.poll(() => page.inputValue('#draft')).toBe('ada')
  })
})

it('「重置」请求失败时旧词还原，期间改过的输入框保留用户的值', async () => {
  await filterPage(
    async (page, server) => {
      server.reject()
      await resetHeld(page, server)
      await page.click('#draft')
      await page.keyboard.type('new')
      await server.release()
      await expect.poll(() => page.inputValue('#search')).toBe('ada')
      expect(await page.inputValue('#amount')).toBe('12')
      expect(await page.inputValue('#draft')).toBe('new')
    },
    { search: 'ada', draft: 'c1', amount: '12' },
  )
})

it('显示的就是默认词时点「重置」，回执不带界面更新也回到默认词', async () => {
  await filterPage(
    async (page, server) => {
      server.unchanged()
      await resetHeld(page, server)
      expect(await page.inputValue('#search')).toBe('')
      await server.release()
      await expect.poll(() => page.inputValue('#search')).toBe('default')
    },
    { search: 'default' },
  )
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
