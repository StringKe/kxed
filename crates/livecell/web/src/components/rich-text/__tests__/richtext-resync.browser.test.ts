import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { launchBrowser } from '#tests/real-browser'
import type { RichTextConfig } from '../config'
import { type AceHost, aceSet, aceValue, carrier, editable, expectCarrier, field, tab, toHtml, toRich, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const render = (value: string, revision: number, config?: Partial<RichTextConfig>) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}"><form data-livecell-submit="save">${field('body', { value, config })}<button id="save" type="submit" data-livecell-validate>Save</button></form></div>`
const actionPage = (value = '', config?: Partial<RichTextConfig>) => `<main data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${render(value, 0, config)}</main>`

for (const [name, rendered] of [
  ['清空', ''],
  ['改写', '<p>server</p>'],
]) {
  it(`分片发送的值在同一次响应里被动作${name}时，以响应里的内容为准`, async () => {
    const html = `<p>${'中文𐐷'.repeat(20_000)}</p>`
    await within(browser, actionPage(), async (page) => {
      const requests: WireMessage[] = []
      await page.route('**/custom', (route) => {
        if (route.request().method() === 'GET') return route.fallback()
        const request = route.request().postDataJSON() as WireMessage
        requests.push(request)
        const effects = request.calls?.length ? [{ kind: 'morph', target: 'p', html: render(rendered, requests.length) }] : []
        return route.fulfill({ json: { version: 1, page: 'p', revision: requests.length, event_id: request.event_id, returns: [], assets: [], effects } })
      })
      await toHtml(page)
      await aceSet(page, html)
      await expectCarrier(page, html)
      await page.click('#save')
      const deadline = Date.now() + 10_000
      while (!requests.some((request) => request.calls?.length) && Date.now() < deadline) await page.waitForTimeout(50)
      await page.locator(`[data-reply="${requests.length}"]`).waitFor()
      await page.waitForFunction(() => !window.element('#save').matches('[aria-busy="true"]'))
      expect(requests.flatMap((request) => request.updates).filter((update) => update.part).length > 1).toBeTruthy()
      expect(await carrier(page)).toBe(rendered)
      expect(await aceValue(page)).toBe(rendered)
    })
  }, 60_000)
}

// 在代码框末尾接着敲，停到 Jodit 记下一步撤销为止。
async function expectStep(page: Page, expected: string, change: () => Promise<unknown>) {
  await change()
  await expectCarrier(page, expected)
  await page.waitForTimeout(450)
}

const expectPress = async (page: Page, key: string, expected: string) => {
  await page.keyboard.press(key)
  await expectCarrier(page, expected)
  await page.waitForTimeout(100)
  expect(await carrier(page)).toBe(expected)
  expect(await aceValue(page)).toBe(expected)
}

const focusEnd = (page: Page) =>
  page.evaluate(() => {
    const { editor } = window.element<AceHost>('.ace_editor').env
    editor.focus()
    editor.navigateFileEnd()
  })

it('代码框里每一步撤销与重做都还原手写的原文', async () => {
  const html = '<p  class=x>a<br/></p>'
  await within(browser, actionPage(html), async (page) => {
    await toHtml(page)
    await focusEnd(page)
    await expectStep(page, html + 'z', () => page.keyboard.type('z'))
    await expectStep(page, html + 'zy', () => page.keyboard.type('y'))
    await expectPress(page, 'ControlOrMeta+z', html + 'z')
    await expectPress(page, 'ControlOrMeta+z', html)
    await expectPress(page, 'ControlOrMeta+Shift+z', html + 'z')
    await expectPress(page, 'ControlOrMeta+Shift+z', html + 'zy')
  })
}, 30_000)

it('画面相同但写法不同的步骤，撤销时能区分开', async () => {
  const written = ['<p>a</p>', '<p  class=x>b</p>', '<p>c</p>', "<p class='x'>b</p>", '<p>d</p>']
  await within(browser, actionPage(written[0]), async (page) => {
    await toHtml(page)
    await focusEnd(page)
    for (const html of written.slice(1)) await expectStep(page, html, () => aceSet(page, html))
    // 只改写法、画面不变的改动不单独成步，撤回紧接着的那一步时它还在。
    await expectStep(page, '<p >d</p>', () => aceSet(page, '<p >d</p>'))
    await expectStep(page, '<p >de</p>', () => aceSet(page, '<p >de</p>'))
    await focusEnd(page)
    await expectPress(page, 'ControlOrMeta+z', '<p >d</p>')
    for (const html of written.slice(0, -1).reverse()) await expectPress(page, 'ControlOrMeta+z', html)
    for (const html of written.slice(1, -1)) await expectPress(page, 'ControlOrMeta+Shift+z', html)
  })
}, 60_000)

it('离开代码框后才完成的整理不改动编辑器内容', async () => {
  await within(browser, actionPage('<div><p>x</p></div>'), async (page) => {
    const gate = Promise.withResolvers<void>()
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
    await expectCarrier(page, '<div><p>xyz</p></div>')
    gate.resolve()
    await page.waitForFunction(() => typeof (window as typeof window & { html_beautify?: unknown }).html_beautify === 'function')
    await page.waitForTimeout(400)
    expect(await editable(page).locator('p').innerText()).toBe('xyz')
    expect(await carrier(page)).toBe('<div><p>xyz</p></div>')
  })
})

it('纯文本代码框里整理的结果写进存储值', async () => {
  await within(browser, actionPage('<div><p>x</p></div>', { options: { sourceEditor: 'area' } }), async (page) => {
    await tab(page, 'html').click()
    await page.locator('textarea.jodit-source__mirror').waitFor()
    await page.locator('[data-action="tidy"]').click()
    await expectCarrier(page, '<div>\n  <p>x</p>\n</div>')
    await toRich(page)
    expect(await carrier(page)).toBe('<div>\n  <p>x</p>\n</div>')
  })
})

it('字段自己移除了按钮时，Jodit 的源码按钮也不出现', async () => {
  await within(browser, actionPage('<p>a</p>', { tools: null, options: { removeButtons: ['italic'] } }), async (page) => {
    await page.locator('.jodit-toolbar-button_bold').waitFor()
    expect(await page.locator('.jodit-toolbar-button_source').count()).toBe(0)
    expect(await page.locator('.jodit-toolbar-button_italic').count()).toBe(0)
  })
})
