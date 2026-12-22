import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 `Alert::warning(..).closable().visible_when(Condition::field("weight").gt(100.0))` 的服务端输出一致，首屏因条件为假带 display:none。
const NUM = `($get(&#39;weight&#39;) == null ? &#39;&#39; : $get(&#39;weight&#39;) + &#39;&#39;)`
const SHOW = `shown &amp;&amp; ((${NUM}.trim() !== &#39;&#39; &amp;&amp; +${NUM} - +${NUM} === 0 &amp;&amp; +${NUM} &gt; 100))`
const body = `
  <button id="set" type="button" x-data="{}" x-on:click="$set('weight', $el.dataset.next)" data-next="150">set</button>
  <div id="alert" class="kxed-alert kxed-color-warning" role="alert" x-data="{shown:true}" x-show="${SHOW}" style="display:none">
    <div class="kxed-alert-body"><p class="kxed-alert-title">Too heavy</p></div>
    <button id="close" class="kxed-close-button" type="button" aria-label="Close" x-on:click="shown=false">x</button>
  </div>`

test('an alert follows the field value: hidden at first, shown above the threshold, hidden again for blank or non-numeric values', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const shown = () => page.locator('#alert').isVisible()
    const write = async (value) => {
      await page.evaluate((next) => (document.getElementById('set').dataset.next = next), value)
      await page.click('#set')
    }
    assert.equal(await shown(), false, 'the first paint honours the server verdict')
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
    assert.equal(await shown(), false, 'a closed alert stays closed when the condition holds again')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

// 编辑页里锁定的字段（disabled / readonly）服务端不给绑定标记，条件仍要按页面上显示的值判断。
test('a condition on a locked field reads the value the page shows', async () => {
  const blank = (path) => `!($get(&#39;${path}&#39;) != null &amp;&amp; ($get(&#39;${path}&#39;) + &#39;&#39;).trim() !== &#39;&#39;)`
  const locked = (path, value) => `<div data-livecell-field="${path}"><input type="hidden" name="${path}" disabled value="${value}"></div>`
  const notice = (path) => `<div id="notice-${path}" role="alert" x-data="{}" x-show="${blank(path)}">Missing</div>`
  const fields = notice('chosen') + notice('empty') + locked('chosen', '42') + locked('empty', '')
  const opened = await openPage(browser, `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/_livecell" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0">${fields}</main>`)
  const { page } = opened
  try {
    await page.waitForSelector('#notice-chosen', { state: 'hidden' })
    assert.equal(await page.locator('#notice-empty').isVisible(), true)
  } finally {
    await opened.close()
  }
})
