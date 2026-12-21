import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, launch, open, sentMessage, within } from './support.mjs'

// /editors 的正文：真实渲染的字段、真实上传端点与服务端校验。编辑器自身的行为细节在 browser/tests/richtext-*.test.mjs。
const [LIGHT] = MODES
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64')
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const text = (value, ...marks) => ({ type: 'text', text: value, ...(marks.length > 0 && { marks }) })

test('headings, marks, an in-app link and an uploaded image are saved and stay editable after the re-render', async () => {
  const opened = await open(browser, '/editors', LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="body"]')
    const editor = field.locator('.ProseMirror')
    const tool = (name) => field.locator(`[data-kxed-richtext-tool="${name}"]`)
    await editor.click()
    await tool('block').click()
    await field.getByRole('menuitemradio', { name: 'Heading 2', exact: true }).click()
    await page.locator('.ProseMirror:focus').waitFor()
    await page.waitForTimeout(50)
    await page.keyboard.type('Title')
    await page.keyboard.press('Enter')
    await tool('bold').click()
    await page.keyboard.type('bold')
    await tool('bold').click()
    await page.keyboard.type(' link')
    for (let step = 0; step < 4; step += 1) await page.keyboard.press('Shift+ArrowLeft')
    await tool('link').click()
    await field.getByLabel('Page').selectOption('widgets')
    await field.getByRole('button', { name: 'Link', exact: true }).last().click()
    // 面板收起后的下一帧焦点才回到编辑区，ProseMirror 聚焦 20ms 后还会写回一次选区。
    await page.locator('.ProseMirror:focus').waitFor()
    await page.waitForTimeout(50)
    await page.keyboard.press('ArrowRight')
    await page.waitForTimeout(50)
    await field.locator('input[type="file"]').setInputFiles({ name: 'dot.png', mimeType: 'image/png', buffer: PNG })
    await page.waitForFunction(() => document.querySelector('.ProseMirror img[data-kxed-token]')?.naturalWidth === 1)
    assert.deepEqual(await axe(page, '[data-livecell-field="body"]'), [])

    await page.locator('[data-livecell-field="release_notes"] textarea').fill('Release notes')
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await page.locator('[data-editor-saves="1"]').waitFor()

    const message = await sentMessage(opened, (body) => body.includes('"save"') && body.includes('field:body'))
    const saved = JSON.parse(message).updates.find((update) => update.path === 'field:body').value
    const [heading, paragraph, image] = saved.content
    assert.deepEqual(heading, { type: 'heading', attrs: { level: 2 }, content: [text('Title')] })
    assert.deepEqual(paragraph, { type: 'paragraph', content: [text('bold', { type: 'bold' }), text(' '), text('link', { type: 'link', attrs: { target: 'widgets' } })] })
    assert.match(image.attrs.token, /^editor\/\d+$/)
    assert.deepEqual([image.type, image.attrs.width, image.attrs.height], ['image', 1, 1])

    await editor.locator('h2').click()
    await page.keyboard.press('End')
    await page.keyboard.type('!')
    assert.equal(await editor.locator('h2').innerText(), 'Title!')
    await tool('undo').click()
    assert.equal(await editor.locator('h2').innerText(), 'Title')
  })
})
