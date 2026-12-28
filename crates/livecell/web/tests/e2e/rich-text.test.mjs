import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, launch, open, within } from './support.mjs'

// /editors 的正文：真实渲染的字段、真实上传端点与服务端保存。编辑器自身的行为细节在 src/components/rich-text/__tests__/。
const [LIGHT] = MODES
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64')
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const CARD = '<h2>Title</h2>\n<div style="display:flex"><div id="cell">left</div><i class="icon"></i></div>'

test('html written in one mode is edited in the other, takes a pasted image and is shown after saving', async () => {
  const opened = await open(browser, '/editors', LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="body"]')
    const mode = (name) => field.locator(`.kxed-richtext-tab[data-mode="${name}"]`)
    const frame = field.locator('iframe.jodit-wysiwyg_iframe')
    const code = field.locator('.ace_editor')
    const stored = () => page.inputValue('#body-value')
    const caretAtEnd = (selector) =>
      frame.evaluate((node, target) => {
        const doc = node.contentDocument
        doc.body.focus()
        doc.getSelection().selectAllChildren(doc.querySelector(target))
        doc.getSelection().collapseToEnd()
      }, selector)
    const height = () => field.locator('.kxed-richtext-body').evaluate((node) => node.offsetHeight)
    await frame.waitFor()
    const rich = await height()
    assert.deepEqual(await axe(page, '[data-livecell-field="body"]'), [])

    await mode('html').click()
    await code.waitFor()
    assert.equal(await frame.isVisible(), false)
    assert.equal(await height(), rich)
    await code.evaluate((node, html) => node.env.editor.setValue(html, 1), CARD)
    await mode('rich').click()
    await frame.waitFor()
    assert.equal(await code.isVisible(), false)
    assert.equal(await stored(), CARD)

    await caretAtEnd('#cell')
    await page.keyboard.type(' cell')
    await frame.evaluate((node, base64) => {
      const files = new DataTransfer()
      files.items.add(new File([Uint8Array.from(atob(base64), (char) => char.charCodeAt(0))], 'dot.png', { type: 'image/png' }))
      node.contentDocument.body.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: files }))
    }, PNG.toString('base64'))
    await field.locator('.kxed-richtext-image[data-state="ready"]').waitFor()

    await page.locator('[data-livecell-field="release_notes"] textarea').fill('Release notes')
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await page.locator('[data-editor-saves="1"]').waitFor()
    assert.match(await stored(), /^<h2>Title<\/h2>\n<div style="display:flex"><div id="cell">left cell<img src="media:editor\/\d+" alt=""><\/div><i class="icon"><\/i><\/div>$/)

    const shown = page.locator('kxed-rich-html')
    assert.equal(await shown.locator('#cell').innerText(), 'left cell')
    await page.waitForFunction(() => document.querySelector('kxed-rich-html').shadowRoot.querySelector('img').naturalWidth === 1)

    // 保存后的渲染没有重建编辑器：接着打字，撤销只退这一次。
    await caretAtEnd('h2')
    await page.keyboard.type('!')
    await page.waitForFunction(() => document.getElementById('body-value').value.startsWith('<h2>Title!</h2>'))
    await field.locator('.jodit-toolbar-button_undo button').first().click()
    await page.waitForFunction(() => document.getElementById('body-value').value.startsWith('<h2>Title</h2>'))
  })
})
