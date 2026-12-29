import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Route } from 'playwright-core'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

async function selectionPage(group: string) {
  const tree = group === 'tree'
  const model = (group === 'list' ? '$list' : '$table') + '.users.selected'
  const path = 'field:' + model
  const keys = ['1', '2']
  const rows = (selected: string[], revision: number) => {
    const items = keys.map((key) => {
      const binding = tree ? `data-livecell-update="${path}" data-livecell-update-value='{"$toggle":"${key}"}' data-livecell-optimistic="false"` : `data-livecell-model="${path}" data-livecell-events="change" data-livecell-value="array"`
      return `<div data-livecell-key="row:${key}"><input type="checkbox" value="${key}" ${binding} ${selected.includes(key) ? 'checked' : ''}></div>`
    })
    return `<div id="lc-p" data-livecell-id="p" data-reply="${revision}" data-livecell-field="${model}">
      ${items.join('')}
      <button id="all" data-livecell-update="${path}" data-livecell-update-value='${group === 'list' ? JSON.stringify(keys) : '{"$page":true}'}' data-livecell-optimistic="false">全选</button>
      <button id="clear" data-livecell-update="${path}" data-livecell-update-value="[]" data-livecell-optimistic="false">清空</button>
      <button id="save" data-livecell-click="save">保存</button>
      <input id="draft" type="checkbox" data-livecell-bind="field:draft">
    </div>`
  }
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${rows([], 0)}</main>`
  const capabilities = { protocol: 1, transport: ['post'] }
  const opened = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  const { page } = opened
  let revision = 0
  let arrival = Promise.withResolvers<Route>()
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    arrival.resolve(route)
    return undefined
  })
  async function reply(expected: unknown, selected: string[] | null) {
    const route = await arrival.promise
    arrival = Promise.withResolvers<Route>()
    const request = route.request().postDataJSON() as { updates: unknown; event_id: string }
    expect(request.updates).toStrictEqual(expected === undefined ? [] : [{ path, value: expected }])
    if (selected === null) {
      await route.fulfill({ json: { event_id: request.event_id } })
      await page.locator('input[data-kxed-busy="false"]').waitFor()
      return
    }
    const effects = [{ kind: 'morph', target: 'p', html: rows(selected, ++revision) }]
    await route.fulfill({ json: { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], effects } })
    await page.locator(`[data-reply="${revision}"]`).waitFor()
  }
  const selected = () => page.locator('[data-livecell-key] input:checked').evaluateAll((boxes: HTMLInputElement[]) => boxes.map((box) => box.value))
  return { ...opened, reply, selected }
}

it.each(['table', 'list', 'tree'])('%s 手动勾选再全选、清空时只同步已确认的行', async (group) => {
  const { page, failures, close, reply, selected } = await selectionPage(group)
  try {
    await page.click('#draft')
    await page.click('input[value="1"]')
    await reply(group === 'tree' ? { $toggle: '1' } : ['1'], ['1'])
    expect(await selected()).toStrictEqual(['1'])
    await page.click('#all')
    await reply(group === 'list' ? ['1', '2'] : { $page: true }, ['1', '2'])
    expect(await selected()).toStrictEqual(['1', '2'])
    await page.click('#clear')
    await reply([], [])
    expect(await selected()).toStrictEqual([])
    expect(await page.isChecked('#draft')).toBe(true)
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it.each(['table', 'list', 'tree'])('%s 旧回执保留后续勾选，本次回执采用服务端实际选中的行', async (group) => {
  const { page, failures, close, reply, selected } = await selectionPage(group)
  try {
    await page.click('input[value="1"]')
    await page.click('input[value="2"]')
    await reply(group === 'tree' ? { $toggle: '1' } : ['1'], ['1'])
    expect(await selected()).toStrictEqual(['1', '2'])
    await reply(group === 'tree' ? { $toggle: '2' } : ['1', '2'], ['1'])
    expect(await selected()).toStrictEqual(['1'])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it.each(['table', 'list'])('%s 刷新不覆盖暂存的选择，随下一次操作提交后按回执清空', async (group) => {
  const { page, failures, close, reply, selected } = await selectionPage(group)
  try {
    await page.evaluate((name) => {
      void window.$kxed.send('refresh')
      window.$kxed.fields.set(`$${name}.users.selected`, ['2'])
    }, group)
    await reply(undefined, ['1'])
    expect(await selected()).toStrictEqual(['2'])
    await page.click('#save')
    await reply(['2'], [])
    expect(await selected()).toStrictEqual([])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('表格在全选回执之前手动勾选一行，按自己提交的集合显示', async () => {
  const { page, failures, close, reply, selected } = await selectionPage('table')
  try {
    await page.click('#all')
    await page.click('input[value="1"]')
    await reply({ $page: true }, ['1', '2'])
    expect(await selected()).toStrictEqual(['1'])
    await reply(['1'], ['1'])
    expect(await selected()).toStrictEqual(['1'])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it.each(['table', 'list'])('%s 回执无效时保留手动选择，下一次操作重发后才能清空', async (group) => {
  const { page, failures, close, reply, selected } = await selectionPage(group)
  try {
    await page.click('input[value="1"]')
    await reply(['1'], null)
    await page.evaluate(() => {
      void window.$kxed.send('refresh')
    })
    await reply(undefined, [])
    expect(await selected()).toStrictEqual(['1'])
    await page.click('#save')
    await reply(['1'], [])
    expect(await selected()).toStrictEqual([])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
