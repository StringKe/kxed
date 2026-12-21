import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame } from './support/real-browser.mjs'
import { alertLine, ALL_TOOLS, carriedDoc, carrier, caretAt, choose, countInputs, DOC_END, DOC_START, docOf, editable, field, fieldRequest, formPage, IMAGE_FILE, inputs, MOD, paragraph, reads, selectAll, text, toolButton, transfer, useTool, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (...content) => ({ type: 'listItem', content })
const list = (type, ...content) => ({ type, content })
const pressed = (page, tool, on) => page.locator(`[data-kxed-richtext-tool="${tool}"][aria-pressed="${on}"]`).waitFor()
const checked = (page, option) => page.locator(`[data-kxed-richtext-option="${option}"][aria-checked="true"]`).waitFor({ state: 'attached' })

test('typing writes the canonical document to the carrier and clearing writes an empty string', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    await countInputs(page)
    await caretAt(page, DOC_END)
    assert.equal(await inputs(page), 0, 'loading and focusing are not edits')
    await page.keyboard.type('Hi')
    assert.equal(await carrier(page), '{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Hi"}]}]}')
    assert.equal(await inputs(page), 2)
    await page.keyboard.press('Backspace')
    await page.keyboard.press('Backspace')
    assert.equal(await carrier(page), '')
  })
})

test('every formatting button produces its node or mark in its own editor only', async () => {
  const word = text('word')
  const cases = {
    bold: paragraph(text('word', [{ type: 'bold' }])),
    italic: paragraph(text('word', [{ type: 'italic' }])),
    underline: paragraph(text('word', [{ type: 'underline' }])),
    strike: paragraph(text('word', [{ type: 'strike' }])),
    quote: { type: 'blockquote', content: [paragraph(word)] },
    code: { type: 'codeBlock', content: [word] },
    bullet: list('bulletList', item(paragraph(word))),
    number: list('orderedList', item(paragraph(word))),
  }
  const value = docOf(paragraph('word'))
  const fields = Object.keys(cases).map((tool) => field(tool, { value }))
  await within(browser, formPage(fields.join('') + field('untouched', { value })), async (page) => {
    for (const [tool, expected] of Object.entries(cases)) {
      await selectAll(page, tool)
      await useTool(page, tool, tool)
      assert.deepEqual(await carriedDoc(page, tool), docOf(expected), tool)
    }
    assert.deepEqual(await carriedDoc(page, 'untouched'), value)
  })
})

test('indent, outdent, undo and redo act on the caret position', async () => {
  const flat = docOf(list('bulletList', item(paragraph('A')), item(paragraph('B'))))
  await within(browser, formPage(field('list', { value: flat }) + field('body', { value: docOf(paragraph('base')) })), async (page) => {
    await caretAt(page, DOC_END, 'list')
    await useTool(page, 'indent', 'list')
    assert.deepEqual(await carriedDoc(page, 'list'), docOf(list('bulletList', item(paragraph('A'), list('bulletList', item(paragraph('B')))))))
    await useTool(page, 'outdent', 'list')
    assert.deepEqual(await carriedDoc(page, 'list'), flat)

    await caretAt(page, DOC_END)
    assert.equal(await toolButton(page, 'undo').isDisabled(), true)
    await page.keyboard.type('!')
    await useTool(page, 'undo')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('base')))
    await useTool(page, 'redo')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('base!')))
  })
})

test('the keyboard shortcut matches the button and pressed states follow the caret', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('aa')) })), async (page) => {
    await selectAll(page)
    await page.keyboard.press(`${MOD}+b`)
    assert.deepEqual(await carriedDoc(page), docOf(paragraph(text('aa', [{ type: 'bold' }]))))
    await pressed(page, 'bold', true)
    await caretAt(page, DOC_END)
    await page.keyboard.press('Enter')
    await choose(page, 'block', 'heading2')
    await page.keyboard.type('Title')
    await checked(page, 'block:heading2')
    await caretAt(page, DOC_START)
    // 有的浏览器把 Mod+ArrowUp 落在当前行的行首，再上一行才回到上一段的加粗文字。
    await page.keyboard.press('ArrowUp')
    await checked(page, 'block:')
    await pressed(page, 'bold', true)
  })
})

test('only the chosen heading levels can be typed', async () => {
  await within(browser, formPage(field('body', { tools: ['heading2'] })), async (page) => {
    await caretAt(page, DOC_END)
    await page.keyboard.type('# one')
    await page.keyboard.press('Enter')
    await page.keyboard.type('## two')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('# one'), { type: 'heading', attrs: { level: 2 }, content: [text('two')] }))
  })
})

test('tools that would exceed the depth limit are disabled', async () => {
  const value = docOf(list('bulletList', item(paragraph('A')), item(paragraph('B'))))
  await within(browser, formPage(field('deep', { value, config: { maxDepth: 5 } }) + field('body', { value })), async (page) => {
    await caretAt(page, DOC_END, 'deep')
    await caretAt(page, DOC_END)
    await page.locator('[data-livecell-field="body"] [data-kxed-richtext-tool="indent"]:enabled').waitFor()
    for (const tool of ['indent', 'quote']) assert.equal(await toolButton(page, tool, 'deep').isDisabled(), true, tool)
    assert.equal(await toolButton(page, 'number', 'deep').isDisabled(), false, 'switching the list type adds no level')
  })
})

test('the toolbar is one tab stop with arrow keys moving between enabled buttons', async () => {
  await within(browser, formPage(field('body', { tools: ['link', 'bold', 'italic', 'undo'] })), async (page) => {
    const stops = () => page.evaluate(() => Array.from(document.querySelectorAll('[data-kxed-richtext-tool]'), (button) => button.tabIndex))
    const focused = () => page.evaluate(() => document.activeElement.dataset.kxedRichtextTool ?? document.activeElement.getAttribute('role'))
    assert.deepEqual(await stops(), [-1, 0, -1, -1], 'the stop skips buttons that start disabled')
    await toolButton(page, 'bold').focus()
    for (const [key, tool] of [
      ['ArrowRight', 'italic'],
      ['ArrowRight', 'bold'],
      ['ArrowLeft', 'italic'],
      ['Home', 'bold'],
      ['End', 'italic'],
    ]) {
      await page.keyboard.press(key)
      assert.equal(await focused(), tool, key)
    }
    assert.deepEqual(await stops(), [-1, -1, 0, -1])
    await page.keyboard.press('Tab')
    assert.equal(await focused(), 'textbox')
  })
})

test('the editable element is named by the field label and no stylesheet is injected', async () => {
  await within(browser, formPage(field('body', { aria: { 'aria-required': 'true' } })), async (page) => {
    const attributes = await editable(page).evaluate((node) => Object.fromEntries(['role', 'aria-multiline', 'aria-labelledby', 'aria-required', 'data-livecell-invalid-for', 'contenteditable'].map((name) => [name, node.getAttribute(name)])))
    assert.deepEqual(attributes, { role: 'textbox', 'aria-multiline': 'true', 'aria-labelledby': 'body-label', 'aria-required': 'true', 'data-livecell-invalid-for': 'body', contenteditable: 'true' })
    assert.equal(await page.locator('style').count(), 1)
    assert.equal(await editable(page).evaluate((node) => getComputedStyle(node).whiteSpaceCollapse), 'break-spaces')
  })
})

test('paragraph direction follows its text and pasted directions are dropped', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('مرحبا'), paragraph('hello')) })), async (page) => {
    const directions = () => editable(page).evaluate((node) => Array.from(node.querySelectorAll('p'), (block) => [getComputedStyle(block).direction, block.getAttribute('dir')]))
    assert.deepEqual(await directions(), [
      ['rtl', 'auto'],
      ['ltr', 'auto'],
    ])
    await selectAll(page)
    await transfer(page, 'paste', { html: '<p dir="rtl">one</p><p dir="rtl">two</p>' })
    assert.deepEqual(await directions(), [
      ['ltr', 'auto'],
      ['ltr', 'auto'],
    ])
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('one'), paragraph('two')))
  })
})

test('a list or quote takes one direction from its first text, whatever the page direction is', async () => {
  const quote = (...content) => ({ type: 'blockquote', content })
  const value = docOf(list('bulletList', item(paragraph('مرحبا'), list('orderedList', item(paragraph('hello'))))), quote(paragraph('مرحبا')), list('orderedList', item(paragraph('hello'))), { type: 'codeBlock', content: [text('مرحبا')] })
  await within(browser, formPage(field('body', { value })), async (page) => {
    for (const dir of ['ltr', 'rtl']) {
      const blocks = await page.evaluate((next) => {
        document.documentElement.dir = next
        return Array.from(document.querySelectorAll('.ProseMirror :is(ul, ol, li, blockquote, p, pre)'), (block) => [block.localName, getComputedStyle(block).direction, block.getAttribute('dir')].join(' ').trim())
      }, dir)
      assert.deepEqual(blocks, ['ul rtl auto', 'li rtl', 'p rtl', 'ol rtl', 'li rtl', 'p rtl', 'blockquote rtl auto', 'p rtl', 'ol ltr auto', 'li ltr', 'p ltr', 'pre ltr ltr'], dir)
    }
    await caretAt(page, DOC_END)
    await page.keyboard.type('x')
    assert.equal((await carrier(page)).includes('dir'), false, 'the direction never enters the value')
  })
})

test('an autofocus field takes the focus on load unless it is locked', async () => {
  for (const locked of ['', 'readonly']) {
    await within(browser, formPage(field('body', { autofocus: true, locked })), async (page) => {
      await nextFrame(page)
      await nextFrame(page)
      assert.equal(await page.evaluate(() => document.activeElement.getAttribute('role')), locked ? null : 'textbox')
    })
  }
})

for (const live of ['blur', 'change']) {
  test(`a field bound to ${live} sends an edit once, when the focus leaves the whole field`, async () => {
    const fields = `<div id="outer">${field('body', { live })}<input id="next" aria-label="Next"></div>`
    await within(browser, formPage(fields), async (page, { writes }) => {
      await page.evaluate(() => {
        window.__left = 0
        const outer = document.getElementById('outer')
        outer.addEventListener('focusout', (event) => {
          if (!outer.contains(event.relatedTarget)) window.__left += 1
        })
      })
      await caretAt(page, DOC_END)
      await page.keyboard.type('ok')
      await toolButton(page, 'bold').focus()
      await nextFrame(page)
      assert.equal(writes.length, 0, 'the toolbar belongs to the field')
      await Promise.all([fieldRequest(page), page.focus('#next')])
      // Playwright 的 focus() 会先让当前元素失焦，多出一次没有去向的 focusout。
      await editable(page).evaluate((node) => node.focus())
      await page.focus('#next')
      await nextFrame(page)
      assert.deepEqual(
        writes.map(({ updates }) => updates),
        [[{ path: 'field:body', value: docOf(paragraph('ok')) }]],
      )
      assert.equal(await page.evaluate(() => window.__left), 0, 'an enclosing popover must not see the focus leave')
    })
  })
}

test('content the editor cannot hold can be cleared and written anew', async () => {
  const value = docOf(paragraph('a'), { type: 'horizontalRule' })
  await within(browser, formPage(field('body', { value })), async (page, { writes }) => {
    await countInputs(page)
    const clear = page.getByRole('button', { name: 'Clear content', exact: true })
    await clear.click()
    await clear.waitFor({ state: 'hidden' })
    await page.locator('.ProseMirror:focus').waitFor()
    await reads(alertLine(page), '')
    assert.equal(await carrier(page), '')
    assert.equal(await inputs(page), 1)
    await caretAt(page, DOC_END)
    await page.keyboard.type('new')
    await Promise.all([fieldRequest(page), page.click('#save')])
    assert.deepEqual(writes[0].updates, [{ path: 'field:body', value: docOf(paragraph('new')) }])
  })
})

test('a value set by the page shows in the editor and can be edited further', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('old')) })), async (page) => {
    await countInputs(page)
    const set = (value) => page.evaluate((next) => window.$kxed.fields.set('body', next), value)
    await set(docOf(paragraph('new')))
    await reads(editable(page), 'new')
    assert.equal(await inputs(page), 0)
    await caretAt(page, DOC_END)
    await page.keyboard.type('!')
    await page.keyboard.press('ArrowLeft')
    await nextFrame(page)
    await page.keyboard.type('?')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('new?!')))
    await set(null)
    await reads(editable(page), '')
  })
})

test('displayed content keeps the empty lines and repeated spaces seen in the editor', async () => {
  const shown = '<div id="shown" class="kxed-rich-text-body"><p>a</p><p dir="auto"></p><p>b  c</p></div>'
  await within(browser, formPage(field('body', { value: docOf(paragraph('a'), paragraph(), paragraph('b  c')) })) + shown, async (page) => {
    const heights = (selector) => page.evaluate((root) => Array.from(document.querySelectorAll(`${root} > p`), (block) => block.getBoundingClientRect().height), selector)
    const [line, empty] = await heights('#shown')
    assert.ok(line > 0)
    assert.equal(empty, line)
    assert.deepEqual(await heights('#shown'), await heights('.ProseMirror'))
    assert.equal(await page.locator('#shown > p').last().innerText(), 'b  c')
  })
})

test('the shared sample document survives a round trip through the editor', async () => {
  const sample = JSON.parse(readFileSync(new URL('../../src/sdui/rich_text/fixtures/all_tools.json', import.meta.url), 'utf8'))
  const files = { '/media/uploads/2026/cover.png': IMAGE_FILE }
  await within(
    browser,
    formPage(field('body', { value: sample, tools: ALL_TOOLS, targets: ['page:42'] })),
    async (page) => {
      await caretAt(page, DOC_END)
      await page.keyboard.type('x')
      assert.notDeepEqual(await carriedDoc(page), sample)
      await page.keyboard.press('Backspace')
      assert.deepEqual(await carriedDoc(page), sample)
    },
    { files },
  )
})

test('a document over the message limit is reported until it is shortened', async () => {
  await within(browser, formPage(field('body', { config: { maxWireBytes: 100 } })), async (page) => {
    await caretAt(page, DOC_END)
    await page.keyboard.type('短')
    await reads(alertLine(page), '')
    await page.keyboard.insertText('长'.repeat(20))
    await reads(alertLine(page), 'Content too long')
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('短' + '长'.repeat(20))))
    await selectAll(page)
    await page.keyboard.press('Backspace')
    await reads(alertLine(page), '')
  })
})
