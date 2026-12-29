import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 SDUI Tabs 非持久化形态同构：Alpine 的 active 决定面板 x-show。
const body = `
  <div class="kxed-tabs" x-data="{active:0}">
    <div class="kxed-tab-list" role="tablist" data-livecell-tabs>
      <button id="t-0" class="kxed-tab" type="button" role="tab" aria-controls="p-0" x-bind:aria-selected="active === 0" x-on:click="active = 0">Basic</button>
      <button id="t-1" class="kxed-tab" type="button" role="tab" aria-controls="p-1" x-bind:aria-selected="active === 1" x-on:click="active = 1">Limits</button>
    </div>
    <div id="p-0" role="tabpanel" aria-labelledby="t-0" x-show="active === 0">
      <div data-livecell-field><input id="name" type="text" value="ok"></div>
    </div>
    <div id="p-1" role="tabpanel" aria-labelledby="t-1" x-cloak x-show="active === 1">
      <div data-livecell-field><input id="quota" type="text" aria-invalid="true"><input type="hidden" aria-invalid="true"></div>
      <div data-livecell-field><input id="burst" type="text"></div>
    </div>
  </div>`

it('每个页签统计自己面板里的无效字段数，之后 aria-invalid 变化时跟着更新', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    expect(await page.getAttribute('#t-1', 'data-kxed-errors')).toBe('1')
    expect(await page.getAttribute('#t-0', 'data-kxed-errors')).toBe(null)
    await page.evaluate(() => window.element('#burst').setAttribute('aria-invalid', 'true'))
    await page.waitForFunction(() => window.element('#t-1').getAttribute('data-kxed-errors') === '2')
    await page.evaluate(() => {
      for (const element of document.querySelectorAll('#p-1 [aria-invalid]')) element.removeAttribute('aria-invalid')
    })
    await page.waitForFunction(() => !window.element('#t-1').hasAttribute('data-kxed-errors'))
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

// 派发服务端校验事件，等焦点落到指定字段后跑断言。
async function reportErrors(markup: string, focused: string, run: (page: Page) => Promise<void>) {
  const entry = await bundle('tests/support/local-first-entry.ts')
  const opened = await openPage(browser, markup, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  const { page } = opened
  try {
    await page.waitForFunction(() => window.kxedLocal !== undefined)
    await page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:validation')))
    await page.waitForFunction((id) => document.activeElement?.id === id, focused, { timeout: 3000 })
    await run(page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('服务端校验错误在未选中的页签里时，先打开该页签再聚焦字段', async () => {
  await reportErrors(body, 'quota', async (page) => {
    expect(await page.getAttribute('#t-1', 'aria-selected')).toBe('true')
    expect(await page.isVisible('#quota')).toBe(true)
  })
})

it('唯一的无效字段外面每一层折叠都从最外层起依次打开', async () => {
  const folded = body.replace(
    '<div data-livecell-field><input id="burst" type="text"></div>',
    `<details id="section"><summary>Advanced</summary>
      <div class="kxed-repeater-item" x-data="{open:false}">
        <div class="kxed-repeater-header"><button type="button" x-on:click="open = !open" :aria-expanded="open">toggle</button></div>
        <div class="kxed-repeater-body" x-show="open"><div data-livecell-field><input id="deep" type="text" aria-invalid="true"></div></div>
      </div>
    </details>`,
  )
  await reportErrors(folded.replace('<input id="quota" type="text" aria-invalid="true"><input type="hidden" aria-invalid="true">', '<input id="quota" type="text">'), 'deep', async (page) => {
    expect(await page.getAttribute('#t-1', 'aria-selected')).toBe('true')
    expect(await page.evaluate(() => window.element<HTMLDetailsElement>('#section').open)).toBe(true)
    expect(await page.isVisible('#deep')).toBe(true)
  })
})

const invalid = (id: string) => `<div data-livecell-field><input id="${id}" type="text" aria-invalid="true"></div>`
const item = (id: string, fields: string) => `
  <div class="kxed-repeater-item" x-data="{open:false}">
    <div class="kxed-repeater-header"><button id="${id}" type="button" x-on:click="open = !open" :aria-expanded="open">toggle</button></div>
    <div class="kxed-repeater-body" x-show="open">${fields}</div>
  </div>`

it('一次提交打开所有含错误的折叠层，并聚焦第一个错误', async () => {
  const markup = `${item('row', invalid('row-a') + invalid('row-b'))}
    <details id="section" class="kxed-section"><summary>Advanced</summary>${invalid('in-section')}</details>
    <div class="kxed-collapse"><details id="panel" class="kxed-collapse-panel"><summary>More</summary>${invalid('in-panel')}</details></div>
    <details id="clean"><summary>No error</summary><input type="text"></details>
    ${invalid('shown')}`
  await reportErrors(markup, 'row-a', async (page) => {
    for (const id of ['row-a', 'row-b', 'in-section', 'in-panel']) expect(await page.isVisible(`#${id}`), id).toBe(true)
    expect(await page.evaluate(() => window.element<HTMLDetailsElement>('#clean').open)).toBe(false)
  })
})

it('错误已经可见时保持当前页签，另一页签里的折叠在选中它时已打开', async () => {
  const markup = body.replace('<input id="quota" type="text" aria-invalid="true"><input type="hidden" aria-invalid="true">', '') + invalid('shown')
  await reportErrors(markup.replace('<div data-livecell-field><input id="burst" type="text"></div>', item('row', invalid('deep'))), 'shown', async (page) => {
    expect(await page.getAttribute('#t-0', 'aria-selected')).toBe('true')
    await page.click('#t-1')
    await page.locator('#deep').waitFor()
  })
})

it('同一个手风琴里有两个错误时只打开第一个面板', async () => {
  const markup = `<details id="first" name="faq"><summary>One</summary>${invalid('one')}</details><details id="second" name="faq"><summary>Two</summary>${invalid('two')}</details>`
  await reportErrors(markup, 'one', async (page) => {
    expect(await page.evaluate(() => [window.element<HTMLDetailsElement>('#first').open, window.element<HTMLDetailsElement>('#second').open])).toStrictEqual([true, false])
  })
})

it('停用的折叠面板保持收起，改为展开下一个无效字段', async () => {
  const markup = `<details id="locked" class="kxed-collapse-panel kxed-collapse-disabled"><summary aria-disabled="true">Locked</summary><div data-livecell-field><input type="text" aria-invalid="true"></div></details>
    <details id="other"><summary>Other</summary><div data-livecell-field><input id="answer" type="text" aria-invalid="true"></div></details>`
  await reportErrors(markup, 'answer', async (page) => {
    expect(await page.evaluate(() => [window.element<HTMLDetailsElement>('#locked').open, window.element<HTMLDetailsElement>('#other').open])).toStrictEqual([false, true])
  })
})

it('错误在手风琴第二个面板时打开它，第一个随之收起', async () => {
  const markup = `<details id="first" name="faq" open><summary>One</summary><div data-livecell-field><input type="text"></div></details>
    <details id="second" name="faq"><summary>Two</summary><div data-livecell-field><input id="answer" type="text" aria-invalid="true"></div></details>`
  await reportErrors(markup, 'answer', async (page) => {
    expect(await page.evaluate(() => [window.element<HTMLDetailsElement>('#first').open, window.element<HTMLDetailsElement>('#second').open])).toStrictEqual([false, true])
  })
})
