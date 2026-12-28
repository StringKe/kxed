import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame } from './support/real-browser.mjs'
import { aceValue, carrier, carries, caret, component, componentPage, editable, field, formPage, IMAGE_FILE, toHtml, toRich, transfer, uploaded, within, PNG } from './support/richtext-page.mjs'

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

// 服务端重渲染到达浏览器的两条路径；没给的项等于服务端没有输出。
const PATHS = {
  'full sync': (page, next) => patch(page, [{ FullSync: { html: component(field('body', next)) } }]),
  'incremental patch': (page, { value = '', aria = {}, locked = '' }) =>
    patch(page, [setAttr(0, 'value', value), setAttr(1, 'data-kxed-richtext-attrs', JSON.stringify({ 'aria-labelledby': 'body-label', ...aria })), locked ? setAttr(1, 'data-kxed-richtext-locked', locked) : { RemoveAttr: { slot: 1, name: 'data-kxed-richtext-locked' } }]),
}

const keepNode = (page) => page.evaluate(() => void (window.__frame = document.querySelector('iframe.jodit-wysiwyg_iframe')))
const sameNode = (page) => page.evaluate(() => window.__frame === document.querySelector('iframe.jodit-wysiwyg_iframe'))
const undo = (page) => page.keyboard.press('ControlOrMeta+z')

for (const [path, sync] of Object.entries(PATHS)) {
  test(`${path}: a re-render of the typed value keeps the editor, the caret and the undo history`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>abc</p>' })), async (page) => {
      await keepNode(page)
      await caret(page, 'p')
      await page.keyboard.type('XY')
      await page.keyboard.press('ArrowLeft')
      await carries(page, '<p>abcXY</p>')
      await sync(page, { value: '<p>abcXY</p>' })
      assert.equal(await sameNode(page), true)
      await page.keyboard.type('Z')
      await carries(page, '<p>abcXZY</p>')
      for (let step = 0; step < 4 && (await carrier(page)) !== '<p>abc</p>'; step += 1) {
        await page.waitForTimeout(350)
        await undo(page)
      }
      await carries(page, '<p>abc</p>')
    })
  })

  test(`${path}: another value from the server replaces the content and leaves nothing to undo`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>old</p>' })), async (page) => {
      await keepNode(page)
      await sync(page, { value: '<p  data-x=1>new</p>' })
      assert.equal(await sameNode(page), true)
      assert.equal(await editable(page).innerText(), 'new')
      assert.equal(await carrier(page), '<p  data-x=1>new</p>')
      await caret(page, 'p')
      await undo(page)
      await page.waitForTimeout(200)
      assert.equal(await editable(page).innerText(), 'new', 'undo must not bring back the replaced document')
      await sync(page, { value: '' })
      assert.equal((await editable(page).innerText()).trim(), '')
      assert.equal(await carrier(page), '')
    })
  })

  test(`${path}: the code box keeps its cursor across a re-render and follows another value`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>abc</p>' })), async (page) => {
      await toHtml(page)
      const cursor = () => page.evaluate(() => document.querySelector('.ace_editor').env.editor.getCursorPosition())
      await page.evaluate(() => {
        const { editor } = document.querySelector('.ace_editor').env
        editor.focus()
        editor.moveCursorTo(0, 4)
      })
      await sync(page, { value: '<p>abc</p>' })
      assert.deepEqual(await cursor(), { row: 0, column: 4 })
      await sync(page, { value: '<p>zzz</p>' })
      assert.equal(await aceValue(page), '<p>zzz</p>')
      await toRich(page)
      assert.equal(await editable(page).innerText(), 'zzz')
    })
  })

  test(`${path}: readonly and disabled lock both modes and unlocking restores them`, async () => {
    const value = '<p>base</p>'
    await within(browser, componentPage(field('body', { value })), async (page) => {
      await keepNode(page)
      const contenteditable = () => editable(page).getAttribute('contenteditable')
      for (const locked of ['readonly', 'disabled']) {
        await sync(page, { value, locked })
        assert.notEqual(await contenteditable(), 'true', locked)
        await editable(page).click({ force: true })
        await page.keyboard.type('no')
        assert.equal(await carrier(page), value)
        await sync(page, { value })
        assert.equal(await contenteditable(), 'true', locked)
      }
      await caret(page, 'p')
      await page.keyboard.type('!')
      await carries(page, '<p>base!</p>')
      await toHtml(page)
      const readonly = () => page.evaluate(() => document.querySelector('.ace_editor').env.editor.getReadOnly())
      await sync(page, { value: '<p>base!</p>', locked: 'readonly' })
      assert.equal(await readonly(), true)
      await sync(page, { value: '<p>base!</p>' })
      assert.equal(await readonly(), false)
    })
  })

  test(`${path}: the server error state lands on the editable element`, async () => {
    await within(browser, componentPage(field('body')), async (page) => {
      await sync(page, { aria: { 'aria-invalid': 'true' } })
      assert.equal(await editable(page).getAttribute('aria-invalid'), 'true')
      await sync(page, {})
      assert.equal(await editable(page).getAttribute('aria-invalid'), null)
    })
  })
}

test('nothing is written back or replaced while the input method is composing', async () => {
  await within(browser, componentPage(field('body', { value: '<p>a</p>' })), async (page) => {
    const ime = await page.context().newCDPSession(page)
    const compose = (text) => ime.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length })
    await caret(page, 'p')
    await compose('ni')
    await page.waitForTimeout(400)
    assert.equal(await carrier(page), '<p>a</p>')
    await PATHS['full sync'](page, { value: '<p>a</p>' })
    await compose('nihao')
    await ime.send('Input.insertText', { text: '你好' })
    await carries(page, '<p>a你好</p>')
  })
})

test('an image that lands during composition waits for the composed text', async () => {
  const gate = Promise.withResolvers()
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page) => {
      const ime = await page.context().newCDPSession(page)
      await caret(page, 'p')
      await page.evaluate(() => document.querySelector('iframe').contentDocument.getSelection().collapseToEnd())
      await transfer(page, 'paste', { files: [{ name: 'a.png', type: 'image/png', body: PNG }] })
      await ime.send('Input.imeSetComposition', { text: 'ni', selectionStart: 2, selectionEnd: 2 })
      gate.resolve()
      await page.waitForTimeout(400)
      assert.equal(await editable(page).locator('img').count(), 0)
      await ime.send('Input.insertText', { text: '你' })
      await carries(page, /你.*<img src="media:a\/b\.png" alt="">|<img src="media:a\/b\.png" alt="">.*你/)
    },
    {
      files: { '/media/a/b.png': IMAGE_FILE },
      upload: async (route) => {
        await gate.promise
        return uploaded('a/b.png')(route)
      },
    },
  )
})

test('a change of configuration rebuilds the editor with the same value', async () => {
  await within(browser, componentPage(field('body', { value: '<p>a</p>' })), async (page) => {
    await keepNode(page)
    await patch(page, [{ FullSync: { html: component(field('body', { value: '<p>a</p>', config: { tools: ['bold'] } })) } }])
    await page.waitForFunction(() => document.querySelector('iframe.jodit-wysiwyg_iframe') && window.__frame !== document.querySelector('iframe.jodit-wysiwyg_iframe'))
    assert.equal(await page.locator('.jodit-container').count(), 1)
    assert.equal(await editable(page).innerText(), 'a')
    assert.equal(await carrier(page), '<p>a</p>')
  })
})

test('a field that takes over the shell of another field gets its own value', async () => {
  await within(browser, componentPage(field('first', { value: '<p>one</p>' })), async (page) => {
    await patch(page, [{ FullSync: { html: component(field('second', { value: '<p>two</p>' })) } }])
    await page.waitForFunction(() => document.querySelector('[data-livecell-field="second"] iframe')?.contentDocument.body.textContent === 'two')
    assert.equal(await page.locator('.jodit-container').count(), 1)
    await caret(page, 'p', undefined, 'second')
    await page.keyboard.type('!')
    await carries(page, '<p>two!</p>', 'second')
  })
})
