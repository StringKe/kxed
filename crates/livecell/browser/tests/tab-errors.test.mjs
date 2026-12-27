import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from './support/real-browser.mjs'

let browser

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

test('each tab counts the invalid fields in its panel and follows later aria-invalid changes', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    assert.equal(await page.getAttribute('#t-1', 'data-kxed-errors'), '1')
    assert.equal(await page.getAttribute('#t-0', 'data-kxed-errors'), null)
    await page.evaluate(() => document.getElementById('burst').setAttribute('aria-invalid', 'true'))
    await page.waitForFunction(() => document.getElementById('t-1').getAttribute('data-kxed-errors') === '2')
    await page.evaluate(() => {
      for (const element of document.querySelectorAll('#p-1 [aria-invalid]')) element.removeAttribute('aria-invalid')
    })
    await page.waitForFunction(() => !document.getElementById('t-1').hasAttribute('data-kxed-errors'))
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

// 派发服务端校验事件，等焦点落到指定字段后跑断言。
async function reportErrors(markup, focused, run) {
  const entry = await bundle('browser/tests/support/local-first-entry.mjs')
  const opened = await openPage(browser, markup, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  const { page } = opened
  try {
    await page.waitForFunction(() => window.kxedLocal !== undefined)
    await page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:validation')))
    await page.waitForFunction((id) => document.activeElement?.id === id, focused, { timeout: 3000 })
    await run(page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('a server validation error inside an unselected tab opens that tab before focusing the field', async () => {
  await reportErrors(body, 'quota', async (page) => {
    assert.equal(await page.getAttribute('#t-1', 'aria-selected'), 'true')
    assert.equal(await page.isVisible('#quota'), true)
  })
})

test('every collapsed layer around the only invalid field is opened, outermost first', async () => {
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
    assert.equal(await page.getAttribute('#t-1', 'aria-selected'), 'true')
    assert.equal(await page.evaluate(() => document.getElementById('section').open), true)
    assert.equal(await page.isVisible('#deep'), true)
  })
})

const invalid = (id) => `<div data-livecell-field><input id="${id}" type="text" aria-invalid="true"></div>`
const item = (id, fields) => `
  <div class="kxed-repeater-item" x-data="{open:false}">
    <div class="kxed-repeater-header"><button id="${id}" type="button" x-on:click="open = !open" :aria-expanded="open">toggle</button></div>
    <div class="kxed-repeater-body" x-show="open">${fields}</div>
  </div>`

test('one submit opens every collapsed layer that holds an error and focuses the first error', async () => {
  const markup = `${item('row', invalid('row-a') + invalid('row-b'))}
    <details id="section" class="kxed-section"><summary>Advanced</summary>${invalid('in-section')}</details>
    <div class="kxed-collapse"><details id="panel" class="kxed-collapse-panel"><summary>More</summary>${invalid('in-panel')}</details></div>
    <details id="clean"><summary>No error</summary><input type="text"></details>
    ${invalid('shown')}`
  await reportErrors(markup, 'row-a', async (page) => {
    for (const id of ['row-a', 'row-b', 'in-section', 'in-panel']) assert.equal(await page.isVisible(`#${id}`), true, id)
    assert.equal(await page.evaluate(() => document.getElementById('clean').open), false)
  })
})

test('a visible error keeps the current tab, and folds inside the other tab are open once it is selected', async () => {
  const markup = body.replace('<input id="quota" type="text" aria-invalid="true"><input type="hidden" aria-invalid="true">', '') + invalid('shown')
  await reportErrors(markup.replace('<div data-livecell-field><input id="burst" type="text"></div>', item('row', invalid('deep'))), 'shown', async (page) => {
    assert.equal(await page.getAttribute('#t-0', 'aria-selected'), 'true')
    await page.click('#t-1')
    await page.locator('#deep').waitFor()
  })
})

test('two errors in one accordion open only the first panel', async () => {
  const markup = `<details id="first" name="faq"><summary>One</summary>${invalid('one')}</details><details id="second" name="faq"><summary>Two</summary>${invalid('two')}</details>`
  await reportErrors(markup, 'one', async (page) => {
    assert.deepEqual(await page.evaluate(() => [document.getElementById('first').open, document.getElementById('second').open]), [true, false])
  })
})

test('a disabled collapse panel stays closed and the next invalid field is revealed instead', async () => {
  const markup = `<details id="locked" class="kxed-collapse-panel kxed-collapse-disabled"><summary aria-disabled="true">Locked</summary><div data-livecell-field><input type="text" aria-invalid="true"></div></details>
    <details id="other"><summary>Other</summary><div data-livecell-field><input id="answer" type="text" aria-invalid="true"></div></details>`
  await reportErrors(markup, 'answer', async (page) => {
    assert.deepEqual(await page.evaluate(() => [document.getElementById('locked').open, document.getElementById('other').open]), [false, true])
  })
})

test('an error in the second accordion panel opens it and lets the first one close', async () => {
  const markup = `<details id="first" name="faq" open><summary>One</summary><div data-livecell-field><input type="text"></div></details>
    <details id="second" name="faq"><summary>Two</summary><div data-livecell-field><input id="answer" type="text" aria-invalid="true"></div></details>`
  await reportErrors(markup, 'answer', async (page) => {
    assert.deepEqual(await page.evaluate(() => [document.getElementById('first').open, document.getElementById('second').open]), [false, true])
  })
})
