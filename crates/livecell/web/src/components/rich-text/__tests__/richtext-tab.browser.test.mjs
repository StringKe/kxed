import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, reaches } from '#tests/real-browser'
import { caret, carries, editable, field, loaded, within } from './richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const drawer = (content) => `<button id="outside" type="button">outside</button>
  <main data-livecell-page="demo" data-livecell-revision="1">
    <div x-data="kxedDrawer({path:'$drawer.edit', open:false, live:false})" x-effect="kxedSync()">
      <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
      <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
      <div class="kxed-drawer" x-show="kxedOpen()">
        <div class="kxed-drawer-backdrop"></div>
        <section id="panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)">${content}</section>
      </div>
    </div>
    <button id="behind" type="button">behind</button>
  </main>`

const focused = (page, id) => reaches(page, '', id)
const inBody = (page) => page.evaluate(() => document.activeElement.matches('iframe.jodit-wysiwyg_iframe') && document.activeElement.contentDocument.hasFocus())
const inPanel = (page) => page.evaluate(() => document.getElementById('panel').contains(document.activeElement))

async function open(page) {
  await page.click('#open')
  await focused(page, 'name')
  // 没有 moveBefore() 的浏览器在抽屉搬进 Portal 时会重新载入 iframe，编辑器随之重建，等它就绪。
  await loaded(page)
  await editable(page).locator('p, li').first().waitFor()
}

// 正文前面有几个模式与宽度按钮不归这里管，按到正文或 limit 次为止；途中焦点一次都不能离开面板。
async function tabToBody(page, key, limit = 10) {
  for (let step = 0; step < limit; step += 1) {
    await page.keyboard.press(key)
    assert.equal(await inPanel(page), true)
    if (await inBody(page)) return
  }
  assert.fail(`${key} never reached the editor body`)
}

test('Tab reaches the editor body in a dialog from both sides, typing lands in it, and leaving stays in the dialog', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}<button id="submit" type="button">go</button>`), async (page) => {
    await open(page)
    await tabToBody(page, 'Tab')
    await page.keyboard.type('X')
    await carries(page, /X/)
    await page.keyboard.press('Shift+Tab')
    assert.equal(await inBody(page), false)
    assert.equal(await inPanel(page), true)

    await tabToBody(page, 'Tab')
    await page.keyboard.press('Tab')
    await focused(page, 'submit')
    await page.keyboard.press('Tab')
    await focused(page, 'name')
    await tabToBody(page, 'Shift+Tab')
  })
})

test('Tab after clicking into the editor body stays in the dialog and wraps to the first field', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}`), async (page) => {
    await open(page)
    await editable(page).locator('p').click()
    assert.equal(await inBody(page), true)
    await page.keyboard.press('Tab')
    await focused(page, 'name')
  })
})

test('Tab after clicking into the editor body goes straight to the next field, not to a toolbar button', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}<input id="next">`), async (page) => {
    await open(page)
    await editable(page).locator('p').click()
    await page.keyboard.press('Tab')
    await focused(page, 'next')
  })
})

// 按 key 直到焦点落到 id 上，返回途中进过正文的字段名。
async function bodiesUntil(page, key, id, limit = 20) {
  const bodies = []
  for (let step = 0; step < limit; step += 1) {
    await page.keyboard.press(key)
    const active = await page.evaluate(() => {
      const element = document.activeElement
      return { id: element.id, body: element.matches('.jodit-wysiwyg_iframe, .jodit-wysiwyg') && element.closest('[data-livecell-field]').dataset.livecellField }
    })
    if (active.id === id) return bodies
    if (active.body) bodies.push(active.body)
  }
  assert.fail(`${key} never reached #${id}`)
}

for (const preset of ['preserve', 'jodit']) {
  test(`the ${preset} editor body is one Tab stop on a page and in a dialog`, async () => {
    const fields = `<input id="name">${field('body', { value: '<p>abc</p>', config: { preset } })}<input id="next">`
    await within(browser, `<main>${fields}</main>`, async (page) => {
      await page.focus('#name')
      assert.deepEqual(await bodiesUntil(page, 'Tab', 'next'), ['body'])
      await page.keyboard.press('Shift+Tab')
      await page.keyboard.type('X')
      await carries(page, /X/)
      assert.deepEqual(await bodiesUntil(page, 'Shift+Tab', 'name'), [])
    })
    await within(browser, drawer(fields), async (page) => {
      await page.click('#open')
      await focused(page, 'name')
      await loaded(page)
      assert.deepEqual(await bodiesUntil(page, 'Tab', 'next'), ['body'])
      assert.deepEqual(await bodiesUntil(page, 'Shift+Tab', 'name'), ['body'])
    })
  })
}

test('a readonly editor body stays in the Tab order and a disabled one leaves it', async () => {
  const fields = `<input id="name">${field('open', { value: '<p>a</p>', locked: 'readonly' })}${field('shut', { value: '<p>b</p>', locked: 'disabled' })}<input id="next">`
  await within(browser, `<main>${fields}</main>`, async (page) => {
    await page.focus('#name')
    assert.deepEqual(await bodiesUntil(page, 'Tab', 'next'), ['open'])
  })
  await within(browser, drawer(fields), async (page) => {
    await page.click('#open')
    await focused(page, 'name')
    await loaded(page)
    assert.deepEqual(await bodiesUntil(page, 'Tab', 'next'), ['open'])
    assert.deepEqual(await bodiesUntil(page, 'Shift+Tab', 'name'), ['open'])
  })
})

test('Tab still indents a list item in a dialog instead of leaving the editor', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<ul><li>one</li><li id="two">two</li></ul>' })}`), async (page) => {
    await open(page)
    await tabToBody(page, 'Tab')
    await caret(page, '#two')
    await page.keyboard.press('Tab')
    assert.equal(await inBody(page), true)
    assert.equal(await editable(page).locator('li li').textContent(), 'two')
  })
})
