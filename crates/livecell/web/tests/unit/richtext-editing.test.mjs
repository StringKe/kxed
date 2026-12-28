import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { CommandQueue } from '../../src/client/command-queue.ts'
import { launchBrowser } from './support/real-browser.mjs'
import FIXTURES from './support/richtext-fixtures.mjs'
import { aceSet, aceValue, carrier, carries, caret, component, editable, field, formPage, tab, toHtml, toRich, within } from './support/richtext-page.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('stored html survives ten mode switches byte for byte and the code box shows it as stored', async () => {
  for (const [name, html] of Object.entries(FIXTURES)) {
    await within(browser, formPage(field('body', { value: html })), async (page, { imported }) => {
      for (let count = 0; count < 10; count += 1) {
        await toHtml(page)
        assert.equal(await aceValue(page), html, `${name}: code box`)
        await toRich(page)
      }
      await page.waitForTimeout(400)
      assert.equal(await carrier(page), html, `${name}: carrier`)
      assert.equal(imported.length, 0, `${name}: nothing is downloaded without an edit`)
    })
  }
}, 240_000)

test('typing in the editor keeps the markup around it, and undoing returns the stored bytes', async () => {
  const html = '<div class="card" style="display: flex; gap: 12px"><div><p>Get 100%</p></div><img src="media:a/b.png"/></div><br/>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await editable(page).locator('img').waitFor()
    assert.equal(await editable(page).locator('img').getAttribute('src'), '/media/a/b.png')
    await caret(page, 'p')
    await page.keyboard.type(' now')
    await carries(page, /Get 100% now<\/p>/)
    const edited = await carrier(page)
    assert.match(edited, /<img src="media:a\/b\.png">/)
    assert.match(edited, /class="card" style="display: flex; gap: 12px"/)
    await page.keyboard.press('ControlOrMeta+z')
    await carries(page, html)
  })
})

test('edits in the code box are stored exactly as typed and undo works across modes', async () => {
  await within(browser, formPage(field('body', { value: '<p>one</p>' })), async (page) => {
    await toHtml(page)
    assert.equal(await page.locator('.jodit-toolbar__box').isVisible(), false)
    // 在末尾接着写：整篇 setValue 是「清空」加「插入」两步，用户敲字与粘贴只有插入。
    await page.evaluate((added) => {
      const { editor } = document.querySelector('.ace_editor').env
      editor.navigateFileEnd()
      editor.insert(added)
    }, '\n<p  class=x>two<br/></p>')
    await carries(page, '<p>one</p>\n<p  class=x>two<br/></p>')
    await toRich(page)
    assert.equal(await page.locator('.jodit-toolbar__box').isVisible(), true)
    assert.equal(await editable(page).locator('p').count(), 2)
    assert.equal(await carrier(page), '<p>one</p>\n<p  class=x>two<br/></p>')
    await page.waitForTimeout(400)
    await caret(page, 'p')
    await page.keyboard.press('ControlOrMeta+z')
    await carries(page, /^<p>one<\/p>$/)
  })
})

test('both modes keep the same height', async () => {
  await within(browser, formPage(field('body', { value: '<p>x</p>' })), async (page) => {
    const height = () => page.locator('.kxed-richtext-body').evaluate((node) => node.getBoundingClientRect().height)
    const rich = await height()
    await toHtml(page)
    assert.equal(await height(), rich)
  })
})

test('Enter in a flex cell breaks the line inside the cell, a cell with paragraphs splits as usual', async () => {
  const html = '<div style="display: flex"><div id="bare">Right</div><div><p>para</p></div></div>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await caret(page, '#bare')
    await page.keyboard.press('Enter')
    await page.keyboard.type('next')
    await carries(page, /<div id="bare">Right<br>next(<br>)?<\/div>/)
    assert.equal(await editable(page).locator(':scope > div > div').count(), 2)
    await caret(page, 'p')
    await page.keyboard.press('Enter')
    await page.keyboard.type('more')
    await carries(page, /<p>para<\/p><p>more<\/p>/)
  })
})

test('the tidy button reindents only when pressed', async () => {
  await within(browser, formPage(field('body', { value: '<div><p>x</p></div>' })), async (page) => {
    await toHtml(page)
    assert.equal(await aceValue(page), '<div><p>x</p></div>')
    await page.locator('[data-action="tidy"]').click()
    await carries(page, '<div>\n  <p>x</p>\n</div>')
  })
})

test('a value longer than one message is submitted in ordered parts that join to the whole', async () => {
  const html = `<p>${'中"\\x𐐷'.repeat(30_000)}</p>`
  await within(browser, formPage(field('body', { value: '' })), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, html)
    await carries(page, html)
    await page.click('#save')
    await page.waitForFunction(() => !document.getElementById('save').matches('[aria-busy="true"]'))
    const deadline = Date.now() + 5_000
    while (!writes.some((write) => write.calls?.length) && Date.now() < deadline) await page.waitForTimeout(50)
    const parts = writes.flatMap((write) => write.updates).filter((update) => update.path === 'field:body')
    assert.ok(parts.length > 1)
    assert.deepEqual(
      parts.map((update) => update.part),
      parts.map((_, index) => ({ index, count: parts.length })),
    )
    assert.equal(parts.map((update) => update.value).join(''), html)
    assert.ok(writes.every((write) => Buffer.byteLength(JSON.stringify(write)) <= 64 * 1024))
    assert.equal(writes.at(-1).calls[0].method, 'save')
  })
})

test('a save right after typing carries the last characters', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>' })), async (page, { writes }) => {
    await caret(page, 'p')
    await page.keyboard.type('bcd')
    await page.evaluate(() => document.getElementById('save').click())
    await page.waitForTimeout(250)
    assert.deepEqual(
      writes.map((write) => write.updates),
      [[{ path: 'field:body', value: '<p>abcd</p>' }]],
    )
  })
})

test('a value over the field limit holds the submit and says why', async () => {
  await within(browser, formPage(field('body', { value: '', config: { maxBytes: 64 } })), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, `<p>${'x'.repeat(100)}</p>`)
    await page.locator('.kxed-richtext-alert', { hasText: 'tooLong' }).waitFor()
    await page.click('#save')
    await page.waitForTimeout(200)
    assert.equal(writes.length, 0)
  })
})

test('a readonly or disabled field cannot be edited', async () => {
  const fields = field('a', { value: '<p>a</p>', locked: 'readonly' }) + field('b', { value: '<p>b</p>', locked: 'disabled' })
  await within(browser, formPage(fields), async (page) => {
    for (const name of ['a', 'b']) {
      assert.notEqual(await editable(page, name).getAttribute('contenteditable'), 'true')
      // disabled 的编辑区 Playwright 视为不可点。
      await editable(page, name).click({ force: true })
      await page.keyboard.type('zz')
      assert.equal(await carrier(page, name), `<p>${name}</p>`)
    }
    assert.equal(await tab(page, 'html', 'b').isDisabled(), true)
    await toHtml(page, 'a')
    assert.equal(await page.evaluate(() => document.querySelector('[data-livecell-field="a"] .ace_editor').env.editor.getReadOnly()), true)
  })
})

test('the editable area is named by the field label', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>' })), async (page) => {
    assert.equal(await editable(page).getAttribute('aria-label'), 'body')
  })
})

test('a live field sends a long value as parts that join to the whole', async () => {
  const html = `<p>${'中文𐐷'.repeat(20_000)}</p>`
  await within(browser, formPage(component(field('body', { value: '', live: 'input' }))), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, html)
    await carries(page, html)
    const parts = () => writes.flatMap((write) => write.updates ?? []).filter((update) => update.part)
    const deadline = Date.now() + 5_000
    while (
      !(
        parts().length &&
        parts().at(-1).part.index === parts().at(-1).part.count - 1 &&
        parts()
          .map((part) => part.value)
          .join('')
          .endsWith(html)
      ) &&
      Date.now() < deadline
    )
      await page.waitForTimeout(50)
    const last = parts().slice(-parts().at(-1).part.count)
    assert.equal(last.map((part) => part.value).join(''), html)
  })
})

test('a value queued after a chain of parts does not merge into a command ahead of the chain', () => {
  const queue = new CommandQueue()
  const command = (value, replace) => ({ scope: 's', target: 'field:body', kind: 'event', operation: 'batch', replace, loading: null, dispatch: { kind: 'event', updates: [{ path: 'field:body', value }], calls: [] } })
  for (const [value, replace] of [
    ['old', true],
    ['long', false],
    ['new', true],
  ])
    queue.enqueue(command(value, replace), {}, () => {})
  assert.deepEqual(
    Array.from({ length: 3 }, () => queue.next('s', () => {})?.dispatch.updates[0].value),
    ['old', 'long', 'new'],
  )
})

test('undo pressed in the code box steps back to the stored bytes', async () => {
  const html = '<p  class=x>a<br/></p>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await toHtml(page)
    await page.evaluate(() => {
      const { editor } = document.querySelector('.ace_editor').env
      editor.focus()
      editor.navigateFileEnd()
    })
    await page.keyboard.type('z')
    await carries(page, html + 'z')
    await page.waitForTimeout(400)
    await page.keyboard.press('ControlOrMeta+z')
    await carries(page, html)
    assert.equal(await aceValue(page), html)
  })
})
