import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { caretAt, carriedDoc, choose, DOC_END, docOf, editable, field, formPage, paragraph, selectAll, text, toolButton, transfer, useTool, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const styled = (attrs) => ({ type: 'textStyle', attrs })
const heading = (attrs, ...content) => ({ type: 'heading', attrs: { level: 2, ...attrs }, content })
const option = (page, name) => page.locator(`[data-kxed-richtext-option="${name}"]`)

test('colour, background and size share one mark and the default drops only its own attribute', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('word')) })), async (page) => {
    /** @type {[string, string, Record<string, string>][]} */
    const steps = [
      ['textColor', 'red', { color: 'red' }],
      ['highlight', 'blue', { color: 'red', background: 'blue' }],
      ['fontSize', 'large', { color: 'red', background: 'blue', size: 'large' }],
      ['textColor', '', { background: 'blue', size: 'large' }],
      ['highlight', '', { size: 'large' }],
    ]
    await selectAll(page)
    for (const [tool, value, attrs] of steps) {
      await choose(page, tool, value)
      assert.deepEqual(await carriedDoc(page), docOf(paragraph(text('word', [styled(attrs)]))), `${tool}:${value}`)
    }
    await choose(page, 'fontSize', '')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('word')))
  })
})

test('alignment and line height go on every selected block and pressing the alignment again removes it', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('one'), heading({}, text('two'))) })), async (page) => {
    await selectAll(page)
    await useTool(page, 'alignCenter')
    await choose(page, 'lineHeight', 'relaxed')
    const both = { textAlign: 'center', lineHeight: 'relaxed' }
    assert.deepEqual(await carriedDoc(page), docOf({ ...paragraph('one'), attrs: both }, heading(both, text('two'))))
    assert.equal(await toolButton(page, 'alignCenter').getAttribute('aria-pressed'), 'true')
    await useTool(page, 'alignCenter')
    await choose(page, 'lineHeight', '')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('one'), heading({}, text('two'))))
  })
})

test('clearing the format keeps links, heading levels and lists', async () => {
  const link = { type: 'link', attrs: { href: 'https://example.com/' } }
  const list = (block) => ({ type: 'bulletList', content: [{ type: 'listItem', content: [block] }] })
  const loud = [{ type: 'bold' }, { type: 'italic' }, link, { type: 'strike' }, styled({ color: 'red', size: 'huge' }), { type: 'underline' }]
  const value = docOf(heading({ textAlign: 'right', lineHeight: 'loose' }, text('title', loud)), list({ ...paragraph(text('item', loud)), attrs: { textAlign: 'center' } }))
  await within(browser, formPage(field('body', { value })), async (page) => {
    await selectAll(page)
    await useTool(page, 'clearFormat')
    assert.deepEqual(await carriedDoc(page), docOf(heading({}, text('title', [link])), list(paragraph(text('item', [link])))))
  })
})

test('pasted inline styles are dropped while the presets the editor writes come along', async () => {
  const html = ['<p style="text-align: center; line-height: 3"><span style="color: red; font-size: 40px">a</span><u>b</u><span data-kxed-text-color="blue" data-kxed-text-size="tiny">c</span></p>', '<p data-kxed-text-align="right" data-kxed-line-height="triple">d</p>'].join('')
  await within(browser, formPage(field('body', { value: docOf(paragraph('old')) })), async (page) => {
    await selectAll(page)
    await transfer(page, 'paste', { html })
    const first = paragraph(text('a'), text('b', [{ type: 'underline' }]), text('c', [styled({ color: 'blue' })]))
    assert.deepEqual(await carriedDoc(page), docOf(first, { ...paragraph('d'), attrs: { textAlign: 'right' } }))
  })
})

test('a dropdown works from the keyboard and Escape returns to the text', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    const back = async () => {
      await page.locator('.ProseMirror:focus').waitFor()
      await option(page, 'fontSize:small').waitFor({ state: 'hidden' })
      await page.waitForTimeout(50)
    }
    await caretAt(page, DOC_END)
    await toolButton(page, 'fontSize').focus()
    await page.keyboard.press('ArrowDown')
    await page.locator('[data-kxed-richtext-option="fontSize:"]:focus').waitFor()
    await page.keyboard.press('Escape')
    await back()
    await page.keyboard.type('a')

    await toolButton(page, 'fontSize').focus()
    await page.keyboard.press('ArrowDown')
    await page.locator('[data-kxed-richtext-option="fontSize:"]:focus').waitFor()
    await page.keyboard.press('ArrowDown')
    await page.locator('[data-kxed-richtext-option="fontSize:small"]:focus').waitFor()
    await page.keyboard.press('Enter')
    await back()
    await page.keyboard.type('b')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph(text('a'), text('b', [styled({ size: 'small' })]))))
    assert.equal(await option(page, 'fontSize:small').getAttribute('aria-checked'), 'true')
    assert.equal(await editable(page).locator('[data-kxed-text-size="small"]').innerText(), 'b')
  })
})

test('a tool that was not opened leaves its presets out of pasted content', async () => {
  await within(browser, formPage(field('body', { tools: ['textColor', 'alignLeft'] })), async (page) => {
    await caretAt(page, DOC_END)
    await transfer(page, 'paste', { html: '<p data-kxed-text-align="right"><span data-kxed-text-color="red" data-kxed-text-size="huge">a</span></p><p><span data-kxed-text-size="huge">b</span></p>' })
    assert.deepEqual(await carriedDoc(page), docOf(paragraph(text('a', [styled({ color: 'red' })])), paragraph('b')))
  })
})
