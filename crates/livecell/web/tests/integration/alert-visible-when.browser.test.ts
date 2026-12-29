import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 `Alert::warning(..).closable().visible_when(Condition::field("weight").gt(100.0))` 的服务端输出一致，首屏因条件为假带 display:none。
const when = (condition: unknown) => `data-kxed-when="${JSON.stringify(condition).replaceAll('&', '&amp;').replaceAll('"', '&quot;')}"`
const body = `
  <button id="set" type="button" x-data="{}" x-on:click="$set('weight', $el.dataset.next)" data-next="150">set</button>
  <div id="alert" class="kxed-alert kxed-color-warning" role="alert" x-data="{shown:true}" ${when(['>', 'weight', 100])} x-show="shown &amp;&amp; $when" style="display:none">
    <div class="kxed-alert-body"><p class="kxed-alert-title">Too heavy</p></div>
    <button id="close" class="kxed-close-button" type="button" aria-label="Close" x-on:click="shown=false">x</button>
  </div>`

it('提示条随字段值显隐：首屏隐藏，超过阈值时显示，值为空白或非数字时再隐藏', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const shown = () => page.locator('#alert').isVisible()
    const write = async (value: string) => {
      await page.evaluate((next) => (window.element('#set').dataset.next = next), value)
      await page.click('#set')
    }
    expect(await shown(), '首屏遵从服务端的判断').toBe(false)
    await write('150')
    await page.waitForSelector('#alert', { state: 'visible' })
    await write('100')
    await page.waitForSelector('#alert', { state: 'hidden' })
    await write('101')
    await page.waitForSelector('#alert', { state: 'visible' })
    for (const blank of ['', '  ', 'abc']) {
      await write(blank)
      await page.waitForSelector('#alert', { state: 'hidden' })
      await write('101')
      await page.waitForSelector('#alert', { state: 'visible' })
    }
    await page.click('#close')
    await page.waitForSelector('#alert', { state: 'hidden' })
    await write('500')
    await page.waitForTimeout(100)
    expect(await shown(), '关掉的提示条在条件再次成立时仍保持关闭').toBe(false)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

// 编辑页里锁定的字段（disabled / readonly）服务端不给绑定标记，条件仍要按页面上显示的值判断。
it('条件引用锁定字段时按页面上显示的值判断', async () => {
  const locked = (path: string, value: string) => `<div data-livecell-field="${path}"><input type="hidden" name="${path}" disabled value="${value}"></div>`
  const notice = (path: string) => `<div id="notice-${path}" role="alert" x-data="{}" ${when(['not', ['filled', path]])} x-show="$when">Missing</div>`
  const fields = notice('chosen') + notice('empty') + locked('chosen', '42') + locked('empty', '')
  const opened = await openPage(browser, `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/_livecell" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0">${fields}</main>`)
  const { page } = opened
  try {
    await page.waitForSelector('#notice-chosen', { state: 'hidden' })
    expect(await page.locator('#notice-empty').isVisible()).toBe(true)
  } finally {
    await opened.close()
  }
})
