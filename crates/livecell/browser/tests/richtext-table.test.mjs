import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { caretAt, carriedDoc, carrier, DOC_END, DOC_START, docOf, editable, field, formPage, IMAGE_FILE, paragraph, PNG, tableAction, toolButton, transfer, useTool, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const head = (value) => ({ type: 'tableHeader', content: [value ? paragraph(value) : paragraph()] })
const cell = (value) => ({ type: 'tableCell', content: [value ? paragraph(value) : paragraph()] })
const row = (...content) => ({ type: 'tableRow', content })
const grid = (...content) => ({ type: 'table', content })
const tables = async (page) => (await carriedDoc(page)).content.filter(({ type }) => type === 'table')
const panel = (page) => page.getByRole('group', { name: 'Table actions' })

test('the button inserts three by three with a header row and puts the caret in its first cell', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    await caretAt(page, DOC_END)
    await useTool(page, 'table')
    await page.keyboard.type('A')
    const blank = row(cell(), cell(), cell())
    assert.deepEqual(await carriedDoc(page), docOf(grid(row(head('A'), head(), head()), blank, blank), paragraph()))
    assert.doesNotMatch(await carrier(page), /colspan|rowspan|colwidth/)
    await panel(page).waitFor()
    for (const tool of ['table', 'block']) assert.equal(await toolButton(page, tool).isDisabled(), true, tool)
    await caretAt(page, DOC_END)
    await panel(page).waitFor({ state: 'hidden' })
    assert.equal(await toolButton(page, 'table').isDisabled(), false)
  })
})

test('a table cannot be put into a list or a quote', async () => {
  const list = { type: 'bulletList', content: [{ type: 'listItem', content: [paragraph('a')] }] }
  const quote = { type: 'blockquote', content: [paragraph('a')] }
  for (const block of [list, quote]) {
    await within(browser, formPage(field('body', { value: docOf(block) })), async (page) => {
      await caretAt(page, DOC_END)
      assert.equal(await toolButton(page, 'table').isDisabled(), true, block.type)
    })
  }
})

test('the panel edits the table around the caret', async () => {
  const value = docOf(grid(row(cell('a'), cell('b')), row(cell('c'), cell('d'))), paragraph('end'))
  /** @type {[string, unknown[]][]} */
  const steps = [
    ['columnRight', [row(cell('a'), cell(), cell('b')), row(cell('c'), cell(), cell('d'))]],
    ['columnLeft', [row(cell(), cell('a'), cell(), cell('b')), row(cell(), cell('c'), cell(), cell('d'))]],
    ['deleteColumn', [row(cell(), cell(), cell('b')), row(cell(), cell(), cell('d'))]],
    ['rowBelow', [row(cell(), cell(), cell('b')), row(cell(), cell(), cell()), row(cell(), cell(), cell('d'))]],
    ['rowAbove', [row(cell(), cell(), cell()), row(cell(), cell(), cell('b')), row(cell(), cell(), cell()), row(cell(), cell(), cell('d'))]],
    ['toggleHeader', [row(head(), head(), head()), row(cell(), cell(), cell('b')), row(cell(), cell(), cell()), row(cell(), cell(), cell('d'))]],
    ['deleteRow', [row(head(), head(), head()), row(cell(), cell(), cell()), row(cell(), cell(), cell('d'))]],
  ]
  await within(browser, formPage(field('body', { value })), async (page) => {
    await caretAt(page, DOC_START)
    for (const [action, rows] of steps) {
      await tableAction(page, action).click()
      assert.deepEqual(await carriedDoc(page), docOf(grid(...rows), paragraph('end')), action)
    }
    await tableAction(page, 'deleteTable').click()
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('end')))
    await panel(page).waitFor({ state: 'hidden' })
  })
})

test('a full table takes no more rows or columns', async () => {
  const cells = (count) => Array.from({ length: count }, () => cell('x'))
  const cases = [
    { value: grid(...cells(50).map((item) => row(item))), off: ['rowAbove', 'rowBelow', 'deleteColumn'], on: ['columnLeft', 'columnRight', 'deleteRow'] },
    { value: grid(row(...cells(10))), off: ['columnLeft', 'columnRight', 'deleteRow'], on: ['rowAbove', 'rowBelow', 'deleteColumn'] },
  ]
  for (const { value, off, on } of cases) {
    await within(browser, formPage(field('body', { value: docOf(value) })), async (page) => {
      await caretAt(page, DOC_END)
      for (const action of off) assert.equal(await tableAction(page, action).isDisabled(), true, action)
      for (const action of on) assert.equal(await tableAction(page, action).isDisabled(), false, action)
    })
  }
  await within(browser, formPage(field('body', { value: docOf(cases[0].value) })), async (page) => {
    await caretAt(page, DOC_END)
    await page.keyboard.press('Tab')
    await page.keyboard.type('y')
    const [table] = await tables(page)
    assert.equal(table.content.length, 50, 'Tab in the last cell must not add a row')
  })
})

const PASTED = {
  'merged cells are split with the content in the first one': ['<table><tr><th colspan="2">h</th></tr><tr><td rowspan="2">a</td><td>b</td></tr><tr><td>c</td></tr></table>', [grid(row(head('h'), head()), row(cell('a'), cell('b')), row(cell(), cell('c')))]],
  'short rows are filled up': ['<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>', [grid(row(cell('a'), cell('b')), row(cell('c'), cell()))]],
  'blocks inside a cell become paragraphs': ['<table><tr><td><h2>t</h2><ul><li>x</li><li>y</li></ul><img src="https://example.com/x.png"></td><td>b</td></tr></table>', [grid(row({ type: 'tableCell', content: [paragraph('t'), paragraph('x'), paragraph('y')] }, cell('b')))]],
}

for (const [name, [html, expected]] of Object.entries(PASTED)) {
  test(`pasting a table: ${name}`, async () => {
    await within(browser, formPage(field('body')), async (page) => {
      await caretAt(page, DOC_END)
      await transfer(page, 'paste', { html })
      assert.deepEqual(await tables(page), expected)
    })
  })
}

test('a pasted table over the limit keeps only its text', async () => {
  const names = Array.from({ length: 11 }, (_, index) => `c${index}`)
  await within(browser, formPage(field('body')), async (page) => {
    await caretAt(page, DOC_END)
    await transfer(page, 'paste', { html: `<table><tr>${names.map((name) => `<td>${name}</td>`).join('')}</tr></table>` })
    assert.deepEqual(await tables(page), [])
    assert.deepEqual((await editable(page).locator('p').allInnerTexts()).filter(Boolean), names)
  })
})

test('a list or an image put into a cell leaves the table valid', async () => {
  const token = 'uploads/a.png'
  const upload = (route) => route.fulfill({ json: { token, name: 'a.png', content_type: 'image/png', size: PNG.length } })
  await within(
    browser,
    formPage(field('body', { value: docOf(grid(row(cell('a'), cell('b'))), paragraph('end')) })),
    async (page) => {
      await caretAt(page, DOC_START)
      await transfer(page, 'paste', { html: '<ul><li>x</li><li>y</li></ul>' })
      const [table] = await tables(page)
      assert.deepEqual([...new Set(table.content[0].content.flatMap(({ content }) => content.map(({ type }) => type)))], ['paragraph'])
      assert.equal((await carrier(page)).includes('bulletList'), false)

      await transfer(page, 'paste', { files: [{ name: 'a.png', type: 'image/png', body: PNG }] })
      await page.locator('.ProseMirror img[data-kxed-token]').waitFor({ state: 'attached' })
      assert.deepEqual(
        (await carriedDoc(page)).content.map(({ type }) => type),
        ['table', 'image', 'paragraph'],
      )
    },
    { files: { [`/media/${token}`]: IMAGE_FILE }, upload },
  )
})

test('a wide table scrolls inside its own box', async () => {
  const wide = grid(row(...Array.from({ length: 10 }, () => cell('unbreakable'.repeat(6)))))
  await within(browser, formPage(field('body', { value: docOf(wide) })), async (page) => {
    const [inner, outer] = await editable(page).evaluate((node) => {
      const box = node.querySelector('[data-kxed-table]')
      return [
        [box.scrollWidth, box.clientWidth],
        [node.scrollWidth, node.clientWidth],
      ]
    })
    assert.ok(inner[0] > inner[1], 'the box scrolls')
    assert.equal(outer[0], outer[1], 'the editor does not')
  })
})
