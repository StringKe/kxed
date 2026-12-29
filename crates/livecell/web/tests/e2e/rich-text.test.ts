import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { MODES, axe, launch, open, within } from './support'

interface AceHost extends HTMLElement {
  env: { editor: { setValue(value: string, cursor: number): void } }
}

// /editors 的正文：真实渲染的字段、真实上传端点与服务端保存。编辑器自身的行为细节在 src/components/rich-text/__tests__/。
const [LIGHT] = MODES
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64')
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const CARD = '<h2>Title</h2>\n<div style="display:flex"><div id="cell">left</div><i class="icon"></i></div>'

it('一种模式写的 html 能在另一种模式编辑，可粘贴图片，保存后显示出来', async () => {
  const opened = await open(browser, '/editors', LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="body"]')
    const mode = (name: string) => field.locator(`.kxed-richtext-tab[data-mode="${name}"]`)
    const frame = field.locator('iframe.jodit-wysiwyg_iframe')
    const code = field.locator('.ace_editor')
    const stored = () => page.inputValue('#body-value')
    const caretAtEnd = (selector: string) =>
      frame.evaluate((node: HTMLIFrameElement, target) => {
        const doc = window.defined(node.contentDocument)
        doc.body.focus()
        const selection = window.defined(doc.getSelection())
        selection.selectAllChildren(window.element(target, doc))
        selection.collapseToEnd()
      }, selector)
    const height = () => field.locator('.kxed-richtext-body').evaluate((node: HTMLElement) => node.offsetHeight)
    await frame.waitFor()
    const rich = await height()
    expect(await axe(page, '[data-livecell-field="body"]')).toStrictEqual([])

    await mode('html').click()
    await code.waitFor()
    expect(await frame.isVisible()).toBe(false)
    expect(await height()).toBe(rich)
    await code.evaluate((node: AceHost, html) => node.env.editor.setValue(html, 1), CARD)
    await mode('rich').click()
    await frame.waitFor()
    expect(await code.isVisible()).toBe(false)
    expect(await stored()).toBe(CARD)

    await caretAtEnd('#cell')
    await page.keyboard.type(' cell')
    await frame.evaluate((node: HTMLIFrameElement, base64) => {
      const files = new DataTransfer()
      files.items.add(new File([Uint8Array.from(atob(base64), (char) => char.charCodeAt(0))], 'dot.png', { type: 'image/png' }))
      window.defined(node.contentDocument).body.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: files }))
    }, PNG.toString('base64'))
    await field.locator('.kxed-richtext-image[data-state="ready"]').waitFor()

    await page.locator('[data-livecell-field="release_notes"] textarea').fill('Release notes')
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await page.locator('[data-editor-saves="1"]').waitFor()
    expect(await stored()).toMatch(/^<h2>Title<\/h2>\n<div style="display:flex"><div id="cell">left cell<img src="media:editor\/\d+" alt=""><\/div><i class="icon"><\/i><\/div>$/)

    const shown = page.locator('kxed-rich-html')
    expect(await shown.locator('#cell').innerText()).toBe('left cell')
    await page.waitForFunction(() => window.element<HTMLImageElement>('img', window.defined(window.element('kxed-rich-html').shadowRoot)).naturalWidth === 1)

    // 保存后的渲染没有重建编辑器：接着打字，撤销只退这一次。
    await caretAtEnd('h2')
    await page.keyboard.type('!')
    await page.waitForFunction(() => window.element<HTMLInputElement>('#body-value').value.startsWith('<h2>Title!</h2>'))
    await field.locator('.jodit-toolbar-button_undo button').first().click()
    await page.waitForFunction(() => window.element<HTMLInputElement>('#body-value').value.startsWith('<h2>Title</h2>'))
  })
})
