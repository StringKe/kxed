import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from '#tests/real-browser'
import { aceValue, carrier, carries, caret, editable, field, formPage, PNG, rows, tab, toHtml, toRich, transfer, within } from './richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const file = { name: 'cover.png', type: 'image/png', body: PNG }
const reply = (token) => ({ json: { token, name: 'a.png', content_type: 'image/png', size: PNG.length } })
const rejected = { status: 422, json: { error: 'rejected', message: 'cannot reach' } }
const external = Array.from({ length: 8 }, (_, index) => `https://cdn.example.com/${index}.png`)
const EIGHT = external.map((url) => `<img src="${url}" alt="">`).join('')

// 前三个请求失败，其余成功；同时记下最多几个请求在途。
function slowImports() {
  const seen = { active: 0, peak: 0 }
  const imports = async (route, count) => {
    seen.peak = Math.max(seen.peak, (seen.active += 1))
    await new Promise((resolve) => setTimeout(resolve, 80))
    seen.active -= 1
    return route.fulfill(count <= 3 ? rejected : reply(`done/${count}.png`))
  }
  return { seen, imports }
}

for (const [name, stored, start] of /** @type {Array<[string, string, Function]>} */ ([
  ['one save of stored content', EIGHT, (page) => page.click('#save')],
  [
    'leaving the code box',
    '',
    async (page) => {
      await toHtml(page)
      await page.evaluate((markup) => document.querySelector('.ace_editor').env.editor.insert(markup), EIGHT)
      await toRich(page)
    },
  ],
])) {
  test(`${name} works through every external image, three at a time, past the ones that fail`, async () => {
    const { seen, imports } = slowImports()
    await within(
      browser,
      formPage(field('body', { value: stored })),
      async (page, { imported }) => {
        await start(page)
        await carries(page, /done\/8\.png/)
        await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="ready"]').length === 5)
        assert.deepEqual(imported.map((request) => request.url).sort(), external)
        assert.equal(seen.peak, 3)
        assert.equal(await page.locator('.kxed-richtext-image[data-state="failed"]').count(), 3)
      },
      { imports, expected: /422/ },
    )
  })
}

test('removing an image that is downloading lets the next one start', async () => {
  await within(
    browser,
    formPage(field('body', { value: EIGHT })),
    async (page, { imported }) => {
      await page.click('#save')
      await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="importing"]').length === 3)
      await rows(page).first().locator('button', { hasText: 'remove' }).click()
      await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="importing"]').length === 3)
      await page.waitForTimeout(200)
      assert.deepEqual(
        imported.map((request) => request.url),
        external.slice(0, 4),
      )
    },
    // 回执一直不来，三个名额都占着。
    { imports: () => new Promise(() => {}) },
  )
})

test('an image being replaced is not imported again while the chosen file uploads', async () => {
  const gate = Promise.withResolvers()
  const url = 'https://cdn.example.com/broken.png'
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { imported, uploads }) => {
      await toHtml(page)
      await page.evaluate((markup) => {
        const { editor } = document.querySelector('.ace_editor').env
        editor.navigateFileEnd()
        editor.insert(markup)
      }, `<img src="${url}" alt="">`)
      await toRich(page)
      await page.locator('.kxed-richtext-image[data-state="failed"]').waitFor()
      const [chooser] = await Promise.all([page.waitForEvent('filechooser'), rows(page).locator('button', { hasText: 'replace' }).click()])
      await chooser.setFiles({ name: file.name, mimeType: file.type, buffer: PNG })
      await caret(page, 'p')
      await page.keyboard.type('b')
      await page.waitForTimeout(600)
      assert.equal(imported.length, 1)
      gate.resolve()
      await carries(page, /<img src="media:chosen\.png" alt="">/)
      assert.equal(uploads.length, 1)
      assert.ok(!(await carrier(page)).includes(url))
    },
    {
      imports: (route) => route.fulfill(rejected),
      upload: async (route) => {
        await gate.promise
        return route.fulfill(reply('chosen.png'))
      },
      expected: /422/,
    },
  )
})

// 上传途中内容被整篇重写，原来的落点已经不存在：图片排到文末。
const STORED = '<p>first</p><p>second</p>'
const AT_END = /^<p>first<\/p><p>second[^<]*<\/p>(<p>)?<img src="media:late\.png" alt="">(<\/p>)?$/
const inRich = async (page) => {
  await caret(page, 'p:last-child')
  await transfer(page, 'drop', { files: [file] })
}

for (const [name, start, disturb] of /** @type {Array<[string, Function, Function]>} */ ([
  ['switching to the code box', inRich, toHtml],
  [
    'switching to the code box and back',
    inRich,
    async (page) => {
      await toHtml(page)
      await toRich(page)
    },
  ],
  [
    'undo',
    async (page) => {
      await caret(page, 'p:last-child')
      await page.keyboard.type('!')
      await page.waitForTimeout(450)
      await transfer(page, 'paste', { files: [file] })
    },
    async (page) => page.keyboard.press('ControlOrMeta+z'),
  ],
  [
    'leaving the code box',
    async (page) => {
      await toHtml(page)
      await page.evaluate(() => {
        const { editor } = document.querySelector('.ace_editor').env
        editor.moveCursorTo(0, 3)
      })
      await transfer(page, 'drop', { files: [file] }, 'body', true)
    },
    toRich,
  ],
])) {
  test(`an upload that lands after ${name} goes to the end of the content`, async () => {
    const gate = Promise.withResolvers()
    await within(
      browser,
      formPage(field('body', { value: STORED })),
      async (page) => {
        await start(page)
        await page.locator('.kxed-richtext-status [role="status"]', { hasText: 'imageUploading' }).waitFor()
        await disturb(page)
        gate.resolve()
        await carries(page, AT_END)
      },
      {
        upload: async (route) => {
          await gate.promise
          return route.fulfill(reply('late.png'))
        },
      },
    )
  })
}

test('a key with capital letters is inserted and round trips as media:<key>', async () => {
  const key = 'Dev/Articles/IMG_0001.JPG'
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page) => {
      await caret(page, 'p')
      await transfer(page, 'drop', { files: [file] })
      await carries(page, new RegExp(`<img src="media:${key}" alt="">`))
      assert.equal(await editable(page).locator('img').getAttribute('src'), `/media/${key}`)
      const stored = await carrier(page)
      await toHtml(page)
      assert.equal(await aceValue(page), stored.replace(`media:${key}`, `/media/${key}`))
      await tab(page, 'rich').click()
      assert.equal(await carrier(page), stored)
    },
    { upload: (route) => route.fulfill(reply(key)) },
  )
})
