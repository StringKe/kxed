import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { alertLine, carriedDoc, caretAt, DOC_END, DOC_START, docOf, editable, field, fieldRequest, formPage, IMAGE_FILE, imeKey, paragraph, PNG, reads, selectAll, toolButton, transfer, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const TOKEN = 'uploads/2026/cover.png'
const SRC = `/media/${TOKEN}`
const files = { [SRC]: IMAGE_FILE }
const stored = (route) => route.fulfill({ json: { token: TOKEN, name: 'cover.png', content_type: 'image/png', size: PNG.length } })
const image = (attrs = {}) => ({ type: 'image', attrs: { token: TOKEN, alt: '', width: 1, height: 1, ...attrs } })
const images = async (page) => ((await carriedDoc(page))?.content ?? []).filter((node) => node.type === 'image')
const fileInput = (page) => page.locator('[x-ref="file"]')
const picked = { name: 'cover.png', mimeType: 'image/png', buffer: PNG }
const transferred = { files: [{ name: 'cover.png', type: 'image/png', body: PNG }] }
const shown = (page) => page.waitForFunction(() => document.querySelector('.ProseMirror img[data-kxed-token]')?.naturalWidth === 1)
const blobUrls = (page) => page.evaluate(() => document.documentElement.outerHTML.includes('blob:'))

const ENTRIES = {
  button: async (page) => {
    const [chooser] = await Promise.all([page.waitForEvent('filechooser'), toolButton(page, 'image').click()])
    await chooser.setFiles(picked)
  },
  // 浏览器「复制图片」同时给出文件与指向原站的 HTML，要取文件。
  paste: (page) => transfer(page, 'paste', { ...transferred, html: '<img src="https://example.com/x.png">' }),
  drop: (page) => transfer(page, 'drop', transferred),
}

for (const [entry, add] of Object.entries(ENTRIES)) {
  test(`${entry}: one upload request puts the stored image into the document`, async () => {
    await within(
      browser,
      formPage(field('body')),
      async (page, { writes, uploads }) => {
        await caretAt(page, DOC_END)
        await add(page)
        await shown(page)
        assert.deepEqual(await images(page), [image()])
        assert.equal(await editable(page).locator('img[data-kxed-token]').getAttribute('src'), SRC)
        assert.equal(uploads.length, 1)
        assert.equal(decodeURIComponent(uploads[0]['x-kxed-upload-field']), 'field:body')
        assert.equal(writes.length, 0, 'the field itself is not written')
      },
      { files, upload: stored },
    )
  })
}

const item = (...content) => ({ type: 'listItem', content })
const bullets = (...items) => ({ type: 'bulletList', content: items })
const [first, second] = ['a.png', 'b.png'].map((token) => image({ token }))
const EMPTY_BLOCKS = {
  'the empty document': ['', docOf(first, second, paragraph('x'))],
  'an empty paragraph after text': [docOf(paragraph('text'), paragraph()), docOf(paragraph('text'), first, second, paragraph('x'))],
  'an empty list item': [docOf(bullets(item(paragraph('A')), item(paragraph()))), docOf(bullets(item(paragraph('A')), item(paragraph('x'), first, second)))],
}

for (const [place, [value, expected]] of Object.entries(EMPTY_BLOCKS)) {
  test(`images put into ${place} keep their order and typing goes on next to them`, async () => {
    const tokens = ['a.png', 'b.png']
    await within(
      browser,
      formPage(field('body', { value })),
      async (page) => {
        await caretAt(page, DOC_END)
        await transfer(page, 'paste', { files: [...transferred.files, ...transferred.files] })
        await page.waitForFunction(() => document.querySelectorAll('.ProseMirror img[data-kxed-token]').length === 2)
        await page.keyboard.type('x')
        assert.deepEqual(await carriedDoc(page), expected)
      },
      {
        files: { '/media/a.png': IMAGE_FILE, '/media/b.png': IMAGE_FILE },
        upload: (route) => route.fulfill({ json: { token: tokens.shift(), name: 'cover.png', content_type: 'image/png', size: PNG.length } }),
      },
    )
  })
}

test('typing into a field that loaded with the focus keeps the image its content ends with', async () => {
  await within(
    browser,
    formPage(field('body', { value: docOf(paragraph('text'), image()), autofocus: true })),
    async (page) => {
      await page.locator('.ProseMirror:focus').waitFor()
      await page.waitForTimeout(50)
      await page.keyboard.type('x')
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('textx'), image()))
    },
    { files },
  )
})

test('an image that finishes after the focus left a blur-bound field is still sent', async () => {
  const gate = Promise.withResolvers()
  await within(
    browser,
    formPage(field('body', { value: docOf(paragraph('text')), live: 'blur' }) + '<input id="next" aria-label="Next">'),
    async (page, { writes }) => {
      await caretAt(page, DOC_START)
      await transfer(page, 'paste', transferred)
      await page.focus('#next')
      assert.equal(writes.length, 0)
      const request = fieldRequest(page)
      gate.resolve()
      await request
      assert.deepEqual(writes[0].updates, [{ path: 'field:body', value: await carriedDoc(page) }])
      assert.equal((await images(page)).length, 1)
    },
    {
      files,
      upload: async (route) => {
        await gate.promise
        return stored(route)
      },
    },
  )
})

test('the form waits for a running upload and moves the focus to its status line', async () => {
  const gate = Promise.withResolvers()
  await within(
    browser,
    formPage(field('body', { value: docOf(paragraph('text')) })),
    async (page, { writes }) => {
      await fileInput(page).setInputFiles(picked)
      await reads(page.locator('.kxed-rich-text-status [role="status"]'), 'Uploading image')
      assert.equal(await blobUrls(page), false)
      await page.click('#save')
      assert.equal(await page.evaluate(() => document.activeElement.className), 'kxed-rich-text-status')
      assert.equal(writes.length, 0)
      gate.resolve()
      await shown(page)
      await reads(page.locator('.kxed-rich-text-status [role="status"]'), '')
      assert.equal(await blobUrls(page), false)
      await Promise.all([fieldRequest(page), page.click('#save')])
      const sent = writes[0].updates.find((update) => update.path === 'field:body')?.value
      assert.deepEqual(
        sent.content.filter((node) => node.type === 'image'),
        [image()],
      )
    },
    {
      files,
      upload: async (route) => {
        await gate.promise
        return stored(route)
      },
    },
  )
})

test('a failed upload is reported and leaves the document alone', async () => {
  const value = docOf(paragraph('text'))
  const replies = [
    { status: 422, json: { error: { code: 'rejected', message: 'Too wide' } } },
    { status: 400, json: {} },
  ]
  await within(
    browser,
    formPage(field('body', { value })),
    async (page, { uploads }) => {
      for (const message of ['Too wide', 'Upload failed']) {
        await fileInput(page).setInputFiles(picked)
        await reads(alertLine(page), message)
        assert.deepEqual(await carriedDoc(page), value)
      }
      assert.equal(uploads.length, 2)
    },
    { upload: (route) => route.fulfill(replies.shift()), expected: /status of 4(00|22)/ },
  )
})

test('files of the wrong type or size are refused before any request', async () => {
  await within(browser, formPage(field('body', { config: { maxBytes: PNG.length } })), async (page, { uploads }) => {
    const refused = [
      [{ name: 'note.txt', mimeType: 'text/plain', buffer: Buffer.from('x') }, 'File type not supported'],
      [{ ...picked, buffer: Buffer.concat([PNG, PNG]) }, 'File too large'],
      [{ ...picked, buffer: Buffer.from('not a png') }, 'File type not supported'],
    ]
    for (const [file, message] of refused) {
      await fileInput(page).setInputFiles(file)
      await reads(alertLine(page), message)
    }
    assert.equal(uploads.length, 0)
    assert.equal(await carriedDoc(page), null)
  })
})

test('the alternative text of a selected image is written to its node', async () => {
  const size = { width: 120, height: 120 }
  await within(
    browser,
    formPage(field('body', { value: docOf(paragraph('text'), image(size)) })),
    async (page, { writes }) => {
      await shown(page)
      await editable(page).locator('img[data-kxed-token]').click()
      const alt = page.locator('[x-ref="imageAlt"]')
      await alt.waitFor({ state: 'visible' })
      await alt.fill('A red door')
      for (const key of ['Enter', 'Escape']) {
        await imeKey(alt, key)
        assert.equal(await alt.isVisible(), true, key)
      }
      await alt.press('Enter')
      await alt.waitFor({ state: 'hidden' })
      assert.deepEqual(await carriedDoc(page), docOf(paragraph('text'), image({ ...size, alt: 'A red door' })))
      assert.equal(writes.length, 0)
    },
    { files },
  )
})

test('an upload that finishes while the link panel is open keeps what was typed there', async () => {
  const gate = Promise.withResolvers()
  await within(
    browser,
    formPage(field('body', { value: docOf(paragraph('text')) })),
    async (page) => {
      await caretAt(page, DOC_START)
      await fileInput(page).setInputFiles(picked)
      await selectAll(page)
      await toolButton(page, 'link').click()
      const url = page.locator('[x-ref="linkUrl"]')
      await url.fill('https://example.com/a')
      gate.resolve()
      await shown(page)
      assert.equal(await url.isVisible(), true)
      assert.equal(await url.inputValue(), 'https://example.com/a')
    },
    {
      files,
      upload: async (route) => {
        await gate.promise
        return stored(route)
      },
    },
  )
})

test('pasted images with a forged token or without a size are dropped before they load', async () => {
  const forged = [
    ['../admin/logout', 'width="1" height="1"'],
    ['/admin/logout', 'width="1" height="1"'],
    ['a%2f..%2fb', 'width="1" height="1"'],
    ['javascript:alert(1)', 'width="1" height="1"'],
    [TOKEN, ''],
    [TOKEN, 'width="0" height="70000"'],
  ]
  await within(browser, formPage(field('body')), async (page) => {
    await caretAt(page, DOC_END)
    const html = forged.map(([token, size]) => `<img data-kxed-token="${token}" ${size}>`).join('')
    await transfer(page, 'paste', { html: `<p>before</p>${html}<p>after</p>` })
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('before'), paragraph('after')))
    assert.equal(await editable(page).locator('img[src]').count(), 0)
  })
})

test('pasted images from other sites are dropped', async () => {
  await within(browser, formPage(field('body')), async (page, { uploads }) => {
    await caretAt(page, DOC_END)
    await transfer(page, 'paste', { html: '<p>before</p><img src="https://example.com/x.png"><p>after</p>' })
    assert.deepEqual(await carriedDoc(page), docOf(paragraph('before'), paragraph('after')))
    assert.equal(await editable(page).locator('img[src]').count(), 0)
    assert.equal(uploads.length, 0)
  })
})
