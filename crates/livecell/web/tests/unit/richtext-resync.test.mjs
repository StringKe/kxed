import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { aceSet, aceValue, carrier, carries, editable, field, tab, toHtml, toRich, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const render = (value, revision, config) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form data-livecell-submit="save">${field('body', { value, config })}<button id="save" type="submit" data-livecell-validate>Save</button></form></div>`
const actionPage = (value = '', config) => `<main data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${render(value, 0, config)}</main>`

for (const [name, rendered] of [
  ['clears', ''],
  ['rewrites', '<p>server</p>'],
]) {
  test(`a value sent in parts takes what the action ${name} it to in the same response`, async () => {
    const html = `<p>${'中文𐐷'.repeat(20_000)}</p>`
    await within(browser, actionPage(), async (page) => {
      const requests = []
      await page.route('**/custom', (route) => {
        if (route.request().method() === 'GET') return route.fallback()
        const request = route.request().postDataJSON()
        requests.push(request)
        const effects = request.calls?.length ? [{ kind: 'morph', target: 'p', html: render(rendered, requests.length) }] : []
        return route.fulfill({ json: { version: 1, page: 'p', revision: requests.length, event_id: request.event_id, returns: [], assets: [], effects } })
      })
      await toHtml(page)
      await aceSet(page, html)
      await carries(page, html)
      await page.click('#save')
      const deadline = Date.now() + 10_000
      while (!requests.some((request) => request.calls?.length) && Date.now() < deadline) await page.waitForTimeout(50)
      await page.locator(`[data-reply="${requests.length}"]`).waitFor()
      await page.waitForFunction(() => !document.getElementById('save').matches('[aria-busy="true"]'))
      assert.ok(requests.flatMap((request) => request.updates).filter((update) => update.part).length > 1)
      assert.equal(await carrier(page), rendered)
      assert.equal(await aceValue(page), rendered)
    })
  }, 60_000)
}

// 在代码框末尾接着敲，停到 Jodit 记下一步撤销为止。
async function step(page, expected, change) {
  await change()
  await carries(page, expected)
  await page.waitForTimeout(450)
}

const press = async (page, key, expected) => {
  await page.keyboard.press(key)
  await carries(page, expected)
  await page.waitForTimeout(100)
  assert.equal(await carrier(page), expected)
  assert.equal(await aceValue(page), expected)
}

const focusEnd = (page) =>
  page.evaluate(() => {
    const { editor } = document.querySelector('.ace_editor').env
    editor.focus()
    editor.navigateFileEnd()
  })

test('every undo and redo step in the code box gives back the text written by hand', async () => {
  const html = '<p  class=x>a<br/></p>'
  await within(browser, actionPage(html), async (page) => {
    await toHtml(page)
    await focusEnd(page)
    await step(page, html + 'z', () => page.keyboard.type('z'))
    await step(page, html + 'zy', () => page.keyboard.type('y'))
    await press(page, 'ControlOrMeta+z', html + 'z')
    await press(page, 'ControlOrMeta+z', html)
    await press(page, 'ControlOrMeta+Shift+z', html + 'z')
    await press(page, 'ControlOrMeta+Shift+z', html + 'zy')
  })
}, 30_000)

test('undo tells apart steps whose documents look the same but were written differently', async () => {
  const written = ['<p>a</p>', '<p  class=x>b</p>', '<p>c</p>', "<p class='x'>b</p>", '<p>d</p>']
  await within(browser, actionPage(written[0]), async (page) => {
    await toHtml(page)
    await focusEnd(page)
    for (const html of written.slice(1)) await step(page, html, () => aceSet(page, html))
    // 只改写法、画面不变的改动不单独成步，撤回紧接着的那一步时它还在。
    await step(page, '<p >d</p>', () => aceSet(page, '<p >d</p>'))
    await step(page, '<p >de</p>', () => aceSet(page, '<p >de</p>'))
    await focusEnd(page)
    await press(page, 'ControlOrMeta+z', '<p >d</p>')
    for (const html of written.slice(0, -1).reverse()) await press(page, 'ControlOrMeta+z', html)
    for (const html of written.slice(1, -1)) await press(page, 'ControlOrMeta+Shift+z', html)
  })
}, 60_000)

test('tidy that arrives after leaving the code box leaves the editor alone', async () => {
  await within(browser, actionPage('<div><p>x</p></div>'), async (page) => {
    const gate = Promise.withResolvers()
    await page.route('**/vendor/beautify*.js', async (route) => {
      await gate.promise
      return route.fallback()
    })
    await toHtml(page)
    await page.locator('[data-action="tidy"]').click()
    await toRich(page)
    await editable(page).locator('p').click()
    await page.keyboard.press('End')
    await page.keyboard.type('yz')
    await carries(page, '<div><p>xyz</p></div>')
    gate.resolve()
    await page.waitForFunction(() => typeof window.html_beautify === 'function')
    await page.waitForTimeout(400)
    assert.equal(await editable(page).locator('p').innerText(), 'xyz')
    assert.equal(await carrier(page), '<div><p>xyz</p></div>')
  })
})

test('tidy in the plain text code box reaches the stored value', async () => {
  await within(browser, actionPage('<div><p>x</p></div>', { options: { sourceEditor: 'area' } }), async (page) => {
    await tab(page, 'html').click()
    await page.locator('textarea.jodit-source__mirror').waitFor()
    await page.locator('[data-action="tidy"]').click()
    await carries(page, '<div>\n  <p>x</p>\n</div>')
    await toRich(page)
    assert.equal(await carrier(page), '<div>\n  <p>x</p>\n</div>')
  })
})

test('the source button of Jodit stays away when the field removes buttons of its own', async () => {
  await within(browser, actionPage('<p>a</p>', { tools: null, options: { removeButtons: ['italic'] } }), async (page) => {
    await page.locator('.jodit-toolbar-button_bold').waitFor()
    assert.equal(await page.locator('.jodit-toolbar-button_source').count(), 0)
    assert.equal(await page.locator('.jodit-toolbar-button_italic').count(), 0)
  })
})
