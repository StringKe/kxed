import type { Browser, Page, Route } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser } from '#tests/real-browser'
import { type AceHost, aceValue, carrier, caret, editable, expectCarrier, field, formPage, PNG, rows, tab, toHtml, toRich, transfer, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const file = { name: 'cover.png', type: 'image/png', body: PNG }
const reply = (token: string) => ({ json: { token, name: 'a.png', content_type: 'image/png', size: PNG.length } })
const rejected = { status: 422, json: { error: 'rejected', message: 'cannot reach' } }
const external = Array.from({ length: 8 }, (_, index) => `https://cdn.example.com/${index}.png`)
const EIGHT = external.map((url) => `<img src="${url}" alt="">`).join('')

// 前三个请求失败，其余成功；同时记下最多几个请求在途。
function slowImports() {
  const seen = { active: 0, peak: 0 }
  const imports = async (route: Route, count: number) => {
    seen.peak = Math.max(seen.peak, (seen.active += 1))
    await new Promise((resolve) => setTimeout(resolve, 80))
    seen.active -= 1
    return route.fulfill(count <= 3 ? rejected : reply(`done/${count}.png`))
  }
  return { seen, imports }
}

const SAVES: [string, string, (page: Page) => Promise<void>][] = [
  ['对已存内容保存一次', EIGHT, (page) => page.click('#save')],
  [
    '离开代码框',
    '',
    async (page) => {
      await toHtml(page)
      await page.evaluate((markup) => window.element<AceHost>('.ace_editor').env.editor.insert(markup), EIGHT)
      await toRich(page)
    },
  ],
]
for (const [name, stored, start] of SAVES) {
  it(`${name}后，外站图片每次三张依次导入，个别失败也继续处理完`, async () => {
    const { seen, imports } = slowImports()
    await within(
      browser,
      formPage(field('body', { value: stored })),
      async (page, { imported }) => {
        await start(page)
        await expectCarrier(page, /done\/8\.png/)
        await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="ready"]').length === 5)
        expect(imported.map((request) => request.url).sort()).toStrictEqual(external)
        expect(seen.peak).toBe(3)
        expect(await page.locator('.kxed-richtext-image[data-state="failed"]').count()).toBe(3)
      },
      { imports, expected: /422/ },
    )
  })
}

it('删掉正在下载的图片后，下一张开始下载', async () => {
  await within(
    browser,
    formPage(field('body', { value: EIGHT })),
    async (page, { imported }) => {
      await page.click('#save')
      await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="importing"]').length === 3)
      await rows(page).first().locator('button', { hasText: 'remove' }).click()
      await page.waitForFunction(() => document.querySelectorAll('.kxed-richtext-image[data-state="importing"]').length === 3)
      await page.waitForTimeout(200)
      expect(imported.map((request) => request.url)).toStrictEqual(external.slice(0, 4))
    },
    // 回执一直不来，三个名额都占着。
    { imports: () => new Promise(() => {}) },
  )
})

it('正在替换的图片在所选文件上传期间不会再次导入', async () => {
  const gate = Promise.withResolvers<void>()
  const url = 'https://cdn.example.com/broken.png'
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { imported, uploads }) => {
      await toHtml(page)
      await page.evaluate((markup) => {
        const { editor } = window.element<AceHost>('.ace_editor').env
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
      expect(imported.length).toBe(1)
      gate.resolve()
      await expectCarrier(page, /<img src="media:chosen\.png" alt="">/)
      expect(uploads.length).toBe(1)
      expect(!(await carrier(page)).includes(url)).toBeTruthy()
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
const inRich = async (page: Page) => {
  await caret(page, 'p:last-child')
  await transfer(page, 'drop', { files: [file] })
}

const LATE: [string, (page: Page) => Promise<void>, (page: Page) => Promise<void>][] = [
  ['切到代码框', inRich, toHtml],
  [
    '切到代码框再切回',
    inRich,
    async (page) => {
      await toHtml(page)
      await toRich(page)
    },
  ],
  [
    '撤销',
    async (page) => {
      await caret(page, 'p:last-child')
      await page.keyboard.type('!')
      await page.waitForTimeout(450)
      await transfer(page, 'paste', { files: [file] })
    },
    async (page) => page.keyboard.press('ControlOrMeta+z'),
  ],
  [
    '离开代码框',
    async (page) => {
      await toHtml(page)
      await page.evaluate(() => {
        const { editor } = window.element<AceHost>('.ace_editor').env
        editor.moveCursorTo(0, 3)
      })
      await transfer(page, 'drop', { files: [file] }, 'body', true)
    },
    toRich,
  ],
]
for (const [name, start, disturb] of LATE) {
  it(`${name}之后才传完的图片插到内容末尾`, async () => {
    const gate = Promise.withResolvers<void>()
    await within(
      browser,
      formPage(field('body', { value: STORED })),
      async (page) => {
        await start(page)
        await page.locator('.kxed-richtext-status [role="status"]', { hasText: 'imageUploading' }).waitFor()
        await disturb(page)
        gate.resolve()
        await expectCarrier(page, AT_END)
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

it('带大写字母的键能插入，并以 media:<key> 往返不变', async () => {
  const key = 'Dev/Articles/IMG_0001.JPG'
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page) => {
      await caret(page, 'p')
      await transfer(page, 'drop', { files: [file] })
      await expectCarrier(page, new RegExp(`<img src="media:${key}" alt="">`))
      expect(await editable(page).locator('img').getAttribute('src')).toBe(`/media/${key}`)
      const stored = await carrier(page)
      await toHtml(page)
      expect(await aceValue(page)).toBe(stored.replace(`media:${key}`, `/media/${key}`))
      await tab(page, 'rich').click()
      expect(await carrier(page)).toBe(stored)
    },
    { upload: (route) => route.fulfill(reply(key)) },
  )
})
