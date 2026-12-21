import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame } from './support/real-browser.mjs'
import { alertLine, carriedDoc, carrier, caretAt, DOC_END, DOC_START, docOf, editable, field, fieldRequest, formPage, imeKey, paragraph, reads, selectAll, text, transfer, useTool, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const plain = docOf(paragraph('word'))
const linked = (attrs) => docOf(paragraph(text('word', [{ type: 'link', attrs }])))
const url = (page) => page.locator('[x-ref="linkUrl"]')
const target = (page) => page.locator('[x-ref="linkTarget"]')
const panelButton = (page, name) => page.getByRole('button', { name, exact: true })

async function openPanel(page) {
  await useTool(page, 'link')
  await url(page).waitFor({ state: 'visible' })
}

async function panelCloses(page) {
  await url(page).waitFor({ state: 'hidden' })
  await nextFrame(page)
}

test('an https address becomes a link and Enter does not submit the outer form', async () => {
  await within(browser, formPage(field('body', { value: plain })), async (page, { writes }) => {
    await selectAll(page)
    await openPanel(page)
    await url(page).fill('https://example.com/a')
    await page.keyboard.press('Enter')
    await panelCloses(page)
    assert.deepEqual(await carriedDoc(page), linked({ href: 'https://example.com/a' }))
    assert.equal(await editable(page).locator('a').getAttribute('href'), 'https://example.com/a')
    assert.equal(writes.length, 0)
  })
})

test('Enter and Escape pressed for the input method neither apply the address nor close the panel', async () => {
  await within(browser, formPage(field('body', { value: plain })), async (page) => {
    await selectAll(page)
    await openPanel(page)
    await url(page).fill('https://example.com/a')
    for (const key of ['Enter', 'Escape']) {
      await imeKey(url(page), key)
      assert.equal(await url(page).isVisible(), true, key)
      assert.deepEqual(await carriedDoc(page), plain, key)
    }
  })
})

test('script and relative addresses are refused and do not block the form afterwards', async () => {
  await within(browser, formPage(field('body', { value: plain })), async (page, { writes }) => {
    await selectAll(page)
    await openPanel(page)
    for (const address of ['javascript:alert(1)', '/docs', 'example.com', 'https:']) {
      await url(page).fill(address)
      await panelButton(page, 'Apply link').click()
      await page.locator('.kxed-rich-text-panel-error').waitFor({ state: 'visible' })
      assert.deepEqual(await carriedDoc(page), plain, address)
    }
    await url(page).press('Escape')
    await panelCloses(page)
    await Promise.all([fieldRequest(page), page.click('#save')])
    assert.equal(writes.length, 1)
  })
})

test('an in-app target replaces the address, refills the panel and can be removed', async () => {
  await within(browser, formPage(field('body', { value: plain, targets: ['page:42', 'page:43'] })), async (page) => {
    await selectAll(page)
    await openPanel(page)
    await target(page).selectOption('page:42')
    await page.locator('[x-ref="linkUrl"]:disabled').waitFor()
    await panelButton(page, 'Apply link').click()
    await panelCloses(page)
    assert.deepEqual(await carriedDoc(page), linked({ target: 'page:42' }))
    assert.equal(await editable(page).locator('a').getAttribute('href'), null)

    await editable(page).locator('a').click()
    await nextFrame(page)
    await openPanel(page)
    assert.equal(await target(page).inputValue(), 'page:42')
    await target(page).selectOption('')
    await url(page).fill('https://example.com/b')
    await panelButton(page, 'Apply link').click()
    await panelCloses(page)
    assert.deepEqual(await carriedDoc(page), linked({ href: 'https://example.com/b' }), 'the whole link changes, not only the caret position')

    await openPanel(page)
    assert.equal(await target(page).inputValue(), '')
    assert.equal(await url(page).inputValue(), 'https://example.com/b')
    await panelButton(page, 'Remove link').click()
    await panelCloses(page)
    assert.deepEqual(await carriedDoc(page), plain)
  })
})

test('pasted links keep safe addresses and lose script addresses', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    await caretAt(page, DOC_END)
    await transfer(page, 'paste', { html: '<p>a <a href="javascript:alert(1)">bad</a> <a href="https://example.com/x">good</a></p>' })
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('a bad ', text('good', [{ type: 'link', attrs: { href: 'https://example.com/x' } }]))))
  })
})

test('pasted in-app targets stay links only when the field offers them', async () => {
  const html = '<p>a <a data-kxed-target="page:42">in</a> <a data-kxed-target="page:9" href="https://example.com/old">old</a> <a data-kxed-target="" href="https://example.com/x">good</a></p>'
  const good = text('good', [{ type: 'link', attrs: { href: 'https://example.com/x' } }])
  const cases = { none: [[], docOf(paragraph('a in old ', good))], some: [['page:42'], docOf(paragraph('a ', text('in', [{ type: 'link', attrs: { target: 'page:42' } }]), ' old ', good))] }
  const fields = Object.entries(cases).map(([name, [targets]]) => field(name, { targets }))
  await within(browser, formPage(fields.join('')), async (page) => {
    for (const [name, [, expected]] of Object.entries(cases)) {
      await caretAt(page, DOC_END, name)
      await transfer(page, 'paste', { html }, name)
      assert.deepEqual(await carriedDoc(page, name), expected, name)
    }
  })
})

test('a stored target that is no longer offered locks the editor', async () => {
  const link = text('word', [{ type: 'link', attrs: { target: 'page:9' } }])
  const value = docOf(paragraph('a '), paragraph(link))
  await within(browser, formPage(field('body', { value, targets: ['page:42'] })), async (page) => {
    await reads(alertLine(page), 'Content cannot be edited here')
    await caretAt(page, DOC_START)
    await page.keyboard.type('x')
    assert.deepEqual(await carriedDoc(page), value)
  })
})
