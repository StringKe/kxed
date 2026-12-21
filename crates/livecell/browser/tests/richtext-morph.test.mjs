import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame } from './support/real-browser.mjs'
import { alertLine, carriedDoc, carrier, caretAt, component, componentPage, countInputs, DOC_END, docOf, editable, field, fieldRequest, formPage, inputs, paragraph, PNG, reads, selectAll, text, toolButton, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function patch(page, ops) {
  const applied = await page.evaluate((list) => {
    const seq = window.__seq ?? 0
    window.__seq = seq + 1
    return window.$kxed.hooks.patchFrame('demo', document.getElementById('lc-demo'), { base_seq: seq, next_seq: seq + 1, templates: [], ops: list })
  }, ops)
  assert.equal(applied, true)
  await nextFrame(page)
}

const setAttr = (slot, name, value) => ({ SetAttr: { slot, name, value, force: true } })

// 服务端重渲染到达浏览器的两条路径；next 的含义与 field 的选项相同，没给的项等于未设置。
const PATHS = {
  'full sync': (page, next) => patch(page, [{ FullSync: { html: component(field('body', next)) } }]),
  'incremental patch': (page, { value = '', aria = {}, locked = '' }) =>
    patch(page, [
      setAttr(0, 'value', typeof value === 'string' ? value : JSON.stringify(value)),
      setAttr(1, 'data-kxed-richtext-attrs', JSON.stringify({ 'aria-labelledby': 'body-label', ...aria })),
      locked ? setAttr(1, 'data-kxed-richtext-locked', locked) : { RemoveAttr: { slot: 1, name: 'data-kxed-richtext-locked' } },
    ]),
}

// 内容与 docOf(paragraph(value)) 相同，键序不同。
const reordered = (value) => `{"content":[{"content":[{"text":"${value}","type":"text"}],"type":"paragraph"}],"type":"doc"}`

const keepNode = (page) => page.evaluate(() => void (window.__node = document.querySelector('#body > .ProseMirror')))
const sameNode = (page) => page.evaluate(() => window.__node === document.querySelector('#body > .ProseMirror'))
const attribute = (page, name) => editable(page).getAttribute(name)

for (const [path, sync] of Object.entries(PATHS)) {
  test(`${path}: a re-render of the typed value keeps the editor, the caret and the undo history`, async () => {
    await within(browser, componentPage(field('body', { value: docOf(paragraph('abc')) })), async (page) => {
      await keepNode(page)
      await caretAt(page, DOC_END)
      await page.keyboard.type('XY')
      await page.keyboard.press('ArrowLeft')
      await nextFrame(page)
      await sync(page, { value: reordered('abcXY') })
      assert.equal(await sameNode(page), true)
      await page.keyboard.type('Z')
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('abcXZY')))
      for (let step = 0; step < 3 && !(await toolButton(page, 'undo').isDisabled()); step += 1) {
        await toolButton(page, 'undo').click()
        await nextFrame(page)
      }
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('abc')))
    })
  })

  test(`${path}: an untouched value with another key order does not move the caret`, async () => {
    await within(browser, componentPage(field('body', { value: docOf(paragraph('abcd')) })), async (page) => {
      await caretAt(page, DOC_END)
      await page.keyboard.press('ArrowLeft')
      await nextFrame(page)
      await sync(page, { value: reordered('abcd') })
      await page.keyboard.type('Z')
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('abcZd')))
    })
  })

  test(`${path}: another document from the server replaces the content without an input event`, async () => {
    await within(browser, componentPage(field('body', { value: docOf(paragraph('old')) })), async (page) => {
      await keepNode(page)
      await countInputs(page)
      await sync(page, { value: docOf(paragraph('new')) })
      assert.equal(await editable(page).innerText(), 'new')
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('new')))
      assert.equal(await inputs(page), 0)
      assert.equal(await sameNode(page), true)
      assert.equal(await toolButton(page, 'undo').isDisabled(), true, 'undo must not bring back the replaced document')
      await sync(page, { value: '' })
      assert.equal((await editable(page).innerText()).trim(), '')
      assert.equal(await inputs(page), 0)
    })
  })

  test(`${path}: readonly and disabled lock the editor and unlocking restores it`, async () => {
    const value = docOf(paragraph('base'))
    await within(browser, componentPage(field('body', { value })), async (page) => {
      for (const [locked, aria] of [
        ['readonly', 'aria-readonly'],
        ['disabled', 'aria-disabled'],
      ]) {
        await sync(page, { value, locked })
        assert.equal(await attribute(page, 'contenteditable'), 'false', locked)
        assert.equal(await attribute(page, aria), 'true', locked)
        assert.equal(await page.locator('[data-kxed-richtext-tool]:enabled').count(), 0, locked)
        await sync(page, { value })
        assert.equal(await attribute(page, 'contenteditable'), 'true', locked)
        assert.equal(await attribute(page, aria), null, locked)
        assert.equal(await toolButton(page, 'bold').isDisabled(), false, locked)
      }
      await caretAt(page, DOC_END)
      await page.keyboard.type('!')
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('base!')))
    })
  })

  test(`${path}: the server error state lands on the editable element`, async () => {
    await within(browser, componentPage(field('body')), async (page) => {
      await sync(page, { aria: { 'aria-invalid': 'true', 'aria-describedby': 'body-error' } })
      assert.equal(await attribute(page, 'aria-invalid'), 'true')
      assert.equal(await attribute(page, 'aria-describedby'), 'body-error')
      await sync(page, {})
      assert.equal(await attribute(page, 'aria-invalid'), null)
      assert.equal(await attribute(page, 'aria-describedby'), null)
    })
  })

  test(`${path}: content the editor cannot hold stays in the carrier until a valid document arrives`, async () => {
    const heading = { type: 'heading', attrs: { level: 2 }, content: [text('Title')] }
    const rule = { type: 'horizontalRule' }
    const cell = { type: 'tableCell', content: [paragraph('a')] }
    const uneven = { type: 'table', content: [1, 2].map((count) => ({ type: 'tableRow', content: Array(count).fill(cell) })) }
    const aligned = { ...paragraph('a'), attrs: { textAlign: 'left' } }
    const broken = [...[docOf(paragraph('a'), rule), docOf(rule), docOf(heading), docOf(uneven), docOf(aligned)].map((doc) => JSON.stringify(doc)), 'not json']
    const tools = ['bold', 'heading3', 'table']
    await within(browser, componentPage(field('body', { tools })), async (page) => {
      await countInputs(page)
      for (const value of broken) {
        await sync(page, { value, tools })
        await reads(alertLine(page), 'Content cannot be edited here')
        assert.equal(await attribute(page, 'contenteditable'), 'false', value)
        assert.equal(await carrier(page), value)
        await sync(page, { value: docOf(paragraph('fine')), tools })
        await reads(alertLine(page), '')
        assert.equal(await attribute(page, 'contenteditable'), 'true', value)
        assert.equal(await editable(page).innerText(), 'fine')
      }
      assert.equal(await inputs(page), 0)
    })
  })

  test(`${path}: the composed text coming back does not interrupt the input method`, async () => {
    await within(browser, componentPage(field('body')), async (page) => {
      const ime = await page.context().newCDPSession(page)
      const compose = (composed) => ime.send('Input.imeSetComposition', { text: composed, selectionStart: composed.length, selectionEnd: composed.length })
      await caretAt(page, DOC_END)
      await compose('に')
      await page.waitForFunction(() => document.getElementById('body-value').value.includes('に'))
      await page.evaluate(() => {
        window.__composed = document.getSelection().anchorNode
        window.__caret = document.getSelection().anchorOffset
        window.__ended = 0
        document.addEventListener('compositionend', () => (window.__ended += 1))
      })
      await sync(page, { value: reordered('に') })
      const undisturbed = await page.evaluate(() => {
        const { anchorNode, anchorOffset } = document.getSelection()
        return window.__ended === 0 && window.__composed.isConnected && anchorNode === window.__composed && anchorOffset === window.__caret
      })
      assert.equal(undisturbed, true)
      await compose('にほ')
      await nextFrame(page)
      await ime.send('Input.insertText', { text: '日本' })
      await page.waitForFunction(() => document.getElementById('body-value').value.includes('日本'))
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('日本')))
    })
  })
}

// 打开后面板移到 body 末端的 Portal，不再位于 morph 事件给出的组件根之内。
const modal = (content) => `<div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
  <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show()">Edit</button>
  <div id="modal" class="kxed-modal" x-show="open"><div class="kxed-modal-panel" role="dialog" aria-modal="true" aria-label="Edit" tabindex="-1" x-ref="kxedModalPanel">${content}</div></div>
</div>`

test('an editor in an open modal follows the value, the lock and the field name of a re-render', async () => {
  const render = (page, name, options) => patch(page, [{ FullSync: { html: component(modal(field(name, options))) } }])
  await within(browser, componentPage(modal(field('body', { value: docOf(paragraph('old')) }))), async (page) => {
    await page.click('#open')
    await page.locator('body > [data-kxed-portal] #body > .ProseMirror').waitFor()
    await render(page, 'body', { value: docOf(paragraph('new')) })
    assert.equal(await editable(page).innerText(), 'new')
    await render(page, 'body', { value: docOf(paragraph('new')), locked: 'readonly' })
    assert.equal(await attribute(page, 'contenteditable'), 'false')
    await render(page, 'other', { value: docOf(paragraph('renamed')) })
    assert.equal(await page.locator('body > [data-kxed-portal] .ProseMirror').count(), 1)
    assert.equal(await editable(page, 'other').innerText(), 'renamed')
    await caretAt(page, DOC_END, 'other')
    await page.keyboard.type('!')
    assert.deepEqual(await carriedDoc(page, 'other'), docOf(paragraph('renamed!')))
  })
})

// 行下标变化只改字段名，按条目身份的路径不变；路径也变了就是另一个字段占用了这个外壳。
for (const [change, path, message] of [
  ['moves to another row index', 'lines.@1.body', 'Upload failed'],
  ['gives its place to another field', 'other', ''],
]) {
  test(`an upload cut off when its field ${change} does not block the form and reads "${message}"`, async () => {
    const gate = Promise.withResolvers()
    const value = docOf(paragraph('text'))
    await within(
      browser,
      formPage(component(field('second', { value, path: 'lines.@1.body' }))),
      async (page) => {
        await page.locator('[x-ref="file"]').setInputFiles({ name: 'cover.png', mimeType: 'image/png', buffer: PNG })
        await reads(page.locator('.kxed-rich-text-status [role="status"]'), 'Uploading image')
        await patch(page, [{ FullSync: { html: component(field('first', { value, path })) } }])
        await reads(page.locator('.kxed-rich-text-status [role="status"]'), '')
        await reads(alertLine(page, 'first'), message)
        assert.equal(await page.locator('[data-kxed-pending]').count(), 0)
        assert.deepEqual(await carriedDoc(page, 'first'), value)
        gate.resolve()
      },
      {
        upload: async (route) => {
          await gate.promise
          return route.abort().catch(() => {})
        },
      },
    )
  })
}

test('rebuilding an autofocus editor leaves the focus where it is', async () => {
  await within(browser, componentPage(field('body', { autofocus: true })), async (page) => {
    await page.locator('.ProseMirror:focus').waitFor()
    await page.evaluate(() => document.activeElement.blur())
    await keepNode(page)
    await patch(page, [{ FullSync: { html: component(field('body', { autofocus: true, tools: ['bold'] })) } }])
    await nextFrame(page)
    assert.equal(await sameNode(page), false)
    assert.equal(await page.evaluate(() => document.activeElement === document.body), true)
  })
})

test('a re-render while the link panel is open keeps the typed address and does not mark the form as changed', async () => {
  const value = docOf(paragraph('word'))
  await within(browser, componentPage(field('body', { value })), async (page) => {
    await page.evaluate(() => {
      window.__edits = 0
      for (const name of ['input', 'change']) document.addEventListener(name, () => (window.__edits += 1))
    })
    await selectAll(page)
    await toolButton(page, 'link').click()
    const url = page.locator('[x-ref="linkUrl"]')
    await url.fill('https://example.com/a')
    await PATHS['full sync'](page, { value })
    assert.equal(await url.isVisible(), true)
    assert.equal(await url.inputValue(), 'https://example.com/a')
    assert.equal(await page.evaluate(() => window.__edits), 0)
  })
})

test('a field that takes over the shell of another field gets its own editor', async () => {
  await within(browser, componentPage(field('first', { value: docOf(paragraph('one')) })), async (page) => {
    await patch(page, [{ FullSync: { html: component(field('second', { value: docOf(paragraph('two')) })) } }])
    assert.equal(await page.locator('.ProseMirror').count(), 1)
    assert.equal(await editable(page, 'second').innerText(), 'two')
    await caretAt(page, DOC_END, 'second')
    await page.keyboard.type('!')
    assert.deepEqual(await carriedDoc(page, 'second'), docOf(paragraph('two!')))
    assert.equal(await toolButton(page, 'undo', 'second').isDisabled(), false)
  })
})

test('loading a document leaves nothing of the replaced one to undo', async () => {
  await within(browser, formPage(field('body', { value: docOf(paragraph('old')) })), async (page) => {
    await selectAll(page)
    await page.keyboard.press('Backspace')
    assert.equal(await carriedDoc(page), null)
    const loaded = docOf(paragraph('new'))
    await page.evaluate((value) => {
      const input = document.getElementById('body-value')
      input.value = value
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }, JSON.stringify(loaded))
    await nextFrame(page)
    assert.equal(await toolButton(page, 'undo').isDisabled(), true)
    assert.equal(await editable(page).innerText(), 'new')
    assert.deepEqual(await carriedDoc(page), loaded)
  })
})

for (const path of ['body', 'lines.@1.body']) {
  test(`a client side error on ${path} marks the editable element, takes the focus and clears on input`, async () => {
    const rules = [{ rule: 'required', message: 'Body required' }]
    await within(browser, formPage(field('body', { rules, path })), async (page, { writes }) => {
      await page.click('#save')
      assert.equal(await attribute(page, 'aria-invalid'), 'true')
      assert.equal(await editable(page).evaluate((node) => node === document.activeElement), true)
      assert.equal(writes.length, 0)
      await caretAt(page, DOC_END)
      await page.keyboard.type('ok')
      assert.equal(await attribute(page, 'aria-invalid'), null)
      await Promise.all([fieldRequest(page), page.click('#save')])
      assert.deepEqual(writes[0].updates.find((update) => update.path === `field:${path}`)?.value, docOf(paragraph('ok')))
    })
  })
}
