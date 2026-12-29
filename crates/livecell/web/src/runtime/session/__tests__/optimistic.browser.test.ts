import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const entry = await bundle('tests/support/local-first-entry.ts')
  const opened = await openPage(browser, body, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  try {
    await opened.page.waitForFunction(() => window.kxedLocal !== undefined)
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const option = (id: string, action: string, params: unknown[], extra = '') => `<button id="${id}" type="button" role="option" aria-selected="false" data-livecell-click="${action}" data-livecell-params='${JSON.stringify(params)}' data-livecell-label="${id.toUpperCase()}" ${extra}>${id}</button>`
const calls = (page: Page) => page.evaluate(() => window.kxedLocal.calls.length)
const settle = (page: Page, index: number, outcome: string) => page.evaluate(([at, how]) => (how === 'reject' ? window.defined(window.kxedLocal.calls[at]).reject(new Error('failed')) : window.defined(window.kxedLocal.calls[at]).resolve({})), [index, outcome] as const)

const statusBody = `
  <form>
    <input id="status" type="hidden" data-livecell-bind="field:status" value="a">
    <span id="label" data-livecell-selected-label="status">A</span>
    ${option('a', '$field.select', ['status', 'a'])}${option('b', '$field.select', ['status', 'b'])}
  </form>`

const status = (page: Page) =>
  page.evaluate(() => ({
    value: window.element<HTMLInputElement>('#status').value,
    label: window.element('#label').textContent,
    selected: ['a', 'b'].map((id) => window.element(`#${id}`).getAttribute('aria-selected') + '/' + window.element(`#${id}`).dataset.livecellSelected),
    seen: window.kxedLocal.fields.get('status'),
  }))

it('select 在命令回应前先写入载体、选项状态与标签，命令失败时回滚', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    expect(await status(page)).toStrictEqual({ value: 'b', label: 'B', selected: ['false/false', 'true/true'], seen: 'b' })
    expect(await calls(page)).toBe(1)
    await settle(page, 0, 'reject')
    expect(await status(page)).toStrictEqual({ value: 'a', label: 'A', selected: ['false/undefined', 'false/undefined'], seen: 'a' })
  })
})

it('select 被接受后保留新值，早于本次点击的 morph 不撤销它', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    await page.evaluate(() => {
      window.element<HTMLInputElement>('#status').value = 'a'
      window.element('#label').textContent = 'A'
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    expect((await status(page)).value).toBe('b')
    expect((await status(page)).label).toBe('B')
    await settle(page, 0, 'resolve')
    expect((await status(page)).value).toBe('b')
  })
})

it('命令在途时控件又被改值，更早的 morph 之后不把点击时的值写回来', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    await page.evaluate(() => {
      const carrier = window.element<HTMLInputElement>('#status')
      carrier.value = 'c'
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
      window.kxedLocal.hooks.emit('morph.updating', {})
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    expect((await status(page)).value).toBe('c')
  })
})

it('本次点击的响应 morph 进来后以服务端值为准，之后的失败不再回滚', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    await page.evaluate(() => {
      window.defined(window.kxedLocal.calls[0]?.tag).respond()
      window.element<HTMLInputElement>('#status').value = 'a'
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    expect((await status(page)).value).toBe('a')
    await settle(page, 0, 'reject')
    expect((await status(page)).value).toBe('a')
  })
})

it('关掉乐观更新时只发命令，忙碌中的乐观选项仍能点击排队', async () => {
  const body = `<form><input id="status" type="hidden" data-livecell-bind="field:status" value="a">${option('b', '$field.select', ['status', 'b'], 'data-livecell-optimistic="false"')}${option('c', '$field.select', ['status', 'c'])}${option('save', 'save', [])}</form>`
  await within(body, async (page) => {
    await page.click('#b')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#status').value)).toBe('a')
    expect(await calls(page)).toBe(1)
    await page.evaluate(() => {
      for (const id of ['c', 'save']) window.element(`#${id}`).dataset.kxedBusy = 'true'
    })
    await page.click('#c')
    await page.click('#save')
    expect(await calls(page), '忙碌的乐观选项进队，忙碌的普通操作被忽略').toBe(2)
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#status').value)).toBe('c')
  })
})

it('toggle 每次点击翻转成员，命令带的是切换操作而不是写入后的值', async () => {
  const body = `<form><input id="tags" type="hidden" data-livecell-bind="field:tags" data-livecell-value="array" value="x">${option('x', '$field.toggle', ['tags', 'x'])}${option('y', '$field.toggle', ['tags', 'y'])}</form>`
  await within(body, async (page) => {
    await page.evaluate(() => window.element('#tags').dispatchEvent(new Event('input', { bubbles: true })))
    await page.click('#y')
    await page.click('#x')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#tags').value)).toBe('y')
    expect(await page.evaluate(() => window.kxedLocal.calls.map((call) => [call.params, call.updates]))).toStrictEqual([
      [['tags', 'y'], []],
      [['tags', 'x'], []],
    ])
    await settle(page, 0, 'reject')
    await settle(page, 1, 'reject')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#tags').value)).toBe('x')
  })
})

it('选中互斥项时清掉其他项，选中其他项时清掉互斥项', async () => {
  const toggle = (value: string) => option(value, '$field.toggle', ['tags', value, ['all']])
  const body = `<form><input id="tags" type="hidden" data-livecell-bind="field:tags" data-livecell-value="array" value="x">${toggle('all')}${toggle('x')}${toggle('y')}</form>`
  await within(body, async (page) => {
    const pick = async (id: string) => {
      await page.click(`#${id}`)
      return page.evaluate(() => [window.element<HTMLInputElement>('#tags').value, [...document.querySelectorAll('button[aria-selected="true"], button[data-livecell-selected="true"]')].map((button) => button.id)])
    }
    expect(await pick('y')).toStrictEqual(['x,y', ['x', 'y']])
    expect(await pick('all')).toStrictEqual(['all', ['all']])
    expect(await pick('x')).toStrictEqual(['x', ['x']])
  })
})

it('date 保留字段上已有的时间，没有时间时用参数里的时间', async () => {
  const body = `<input id="at" type="hidden" data-livecell-bind="field:at" value="2026-01-01T09:30">${option('d', '$field.date', ['at', '2026-02-03', '18:00'])}<input id="bare" type="hidden" data-livecell-bind="field:bare" value="">${option('e', '$field.date', ['bare', '2026-02-03', '18:00'])}`
  await within(body, async (page) => {
    await page.click('#d')
    await page.click('#e')
    expect(await page.evaluate(() => [window.element<HTMLInputElement>('#at').value, window.element<HTMLInputElement>('#bare').value])).toStrictEqual(['2026-02-03T09:30', '2026-02-03T18:00'])
  })
})

it('update 把值写进载体并移动按下状态，忙碌时控件的更新不被忽略', async () => {
  const body = `<input id="view" type="hidden" data-livecell-bind="field:view" value="list">
    <button id="list" type="button" aria-pressed="true" data-livecell-update="field:view" data-livecell-update-value='"list"'>l</button>
    <button id="grid" type="button" aria-pressed="false" data-livecell-update="field:view" data-livecell-update-value='"grid"'>g</button>
    <button id="intent" type="button" data-livecell-update="field:view" data-livecell-update-value='{"$toggle":"r1"}'>i</button>
    <input id="all" type="checkbox" data-livecell-update="field:picked" data-livecell-update-value='["1"]'>`
  await within(body, async (page) => {
    await page.click('#grid')
    expect(await page.evaluate(() => [window.element<HTMLInputElement>('#view').value, ...['list', 'grid'].map((id) => window.element(`#${id}`).getAttribute('aria-pressed'))])).toStrictEqual(['grid', 'false', 'true'])
    await settle(page, 0, 'reject')
    expect(await page.evaluate(() => [window.element<HTMLInputElement>('#view').value, ...['list', 'grid'].map((id) => window.element(`#${id}`).getAttribute('aria-pressed'))])).toStrictEqual(['list', 'true', 'false'])
    await page.click('#intent')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#view').value), '意图对象交给服务端处理').toBe('list')
    await page.evaluate(() => {
      for (const id of ['all', 'grid']) window.element(`#${id}`).dataset.kxedBusy = 'true'
    })
    const before = await calls(page)
    await page.click('#grid')
    expect(await calls(page), '忙碌按钮的更新被忽略').toBe(before)
    await page.click('#all')
    expect(await calls(page), '忙碌控件的更新进队').toBe(before + 1)
  })
})

it('标了 optimistic=false 的 update 即使值是数组也只发命令', async () => {
  const body = `<input id="row" type="checkbox" data-livecell-bind="field:picked" data-livecell-value="array" value="r1" checked>
    <button id="clear" type="button" aria-checked="true" data-livecell-optimistic="false" data-livecell-update="field:picked" data-livecell-update-value='[]'>clear</button>`
  await within(body, async (page) => {
    await page.click('#clear')
    expect(await calls(page)).toBe(1)
    expect(await page.evaluate(() => [window.element<HTMLInputElement>('#row').checked, window.element('#clear').getAttribute('aria-checked'), window.element('#clear').dataset.livecellSelected ?? null])).toStrictEqual([true, 'true', null])
  })
})
