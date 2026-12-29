import type { Browser, Page, Route } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { launchBrowser } from '#tests/real-browser'
import { type AceHost, aceValue, alertLine, carrier, caret, editable, expectCarrier, field, formPage, IMAGE_FILE, PNG, rows, type Sent, tab, toHtml, toolButton, toRich, transfer, uploaded, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const KEY = 'dev/articles/image/1.png'
const SHOWN = `/media/${KEY}`
const file = { name: 'cover.png', type: 'image/png', body: PNG }
const DATA = `data:image/png;base64,${PNG.toString('base64')}`
const EXTERNAL = 'https://cdn.example.com/a.png?w=1&h=2'
const ok = { upload: uploaded(KEY), imports: uploaded(KEY) }
const rejected = (message: string) => (route: Route) => route.fulfill({ status: 422, json: { error: 'rejected', message } })

const save = async (page: Page) => {
  await page.click('#save')
  await page.waitForTimeout(250)
}
const submitted = (writes: Sent['writes']) => writes.filter((write) => write.calls?.length)

// 代码框里的光标处插入，与用户敲字、粘贴文字产生的改动相同。
const insert = (page: Page, text: string) =>
  page.evaluate((added) => {
    const { editor } = window.element<AceHost>('.ace_editor').env
    editor.focus()
    editor.navigateFileEnd()
    editor.insert(added)
  }, text)

const ENTRIES: Record<string, (page: Page) => Promise<void>> = {
  在编辑区粘贴: async (page) => {
    await caret(page, 'p')
    await page.evaluate(() => window.defined(window.defined(window.element<HTMLIFrameElement>('iframe').contentDocument).getSelection()).collapseToEnd())
    await transfer(page, 'paste', { files: [file] })
  },
  往编辑区拖放: async (page) => transfer(page, 'drop', { files: [file] }),
  在图片对话框里选择: async (page) => {
    await caret(page, 'p')
    await toolButton(page, 'image').click()
    await page.locator('.jodit-popup input[type="file"]').setInputFiles({ name: file.name, mimeType: file.type, buffer: PNG })
  },
  在代码框粘贴: async (page) => {
    await toHtml(page)
    await insert(page, '')
    await transfer(page, 'paste', { files: [file] }, 'body', true)
  },
  往代码框拖放: async (page) => {
    await toHtml(page)
    await insert(page, '')
    await transfer(page, 'drop', { files: [file] }, 'body', true)
  },
}

for (const [entry, add] of Object.entries(ENTRIES)) {
  it(`${entry}图片时，文件只上传一次并存为 media:<key>`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>text</p>' })),
      async (page, { uploads, writes }) => {
        await add(page)
        await expectCarrier(page, new RegExp(`<img src="media:${KEY}" alt="">`))
        expect(uploads.length).toBe(1)
        expect(decodeURIComponent(defined(uploads[0]?.['x-kxed-upload-field'], '上传请求的字段头'))).toBe('field:body')
        expect(!(await carrier(page)).includes('data:')).toBeTruthy()
        expect(await rows(page).getAttribute('data-state')).toBe('ready')
        await save(page)
        expect(submitted(writes).length).toBe(1)
      },
      ok,
    )
  })
}

it('图片在存储里是 media:<key>、在两种编辑器里是真实地址，来回切换不走样', async () => {
  const stored = `<div style="background: url('media:${KEY}')"><img src="media:${KEY}" srcset="media:${KEY} 1x, media:${KEY} 2x" alt=""></div><p><a href="https://other.example/media/${KEY}">out</a></p>`
  await within(browser, formPage(field('body', { value: stored })), async (page) => {
    expect(await editable(page).locator('img').getAttribute('src')).toBe(SHOWN)
    await toHtml(page)
    const shown = await aceValue(page)
    expect(shown).toBe(stored.replaceAll(`media:${KEY}`, SHOWN).replace(`https://other.example${SHOWN}`, `https://other.example/media/${KEY}`))
    await insert(page, '<p>more</p>')
    await expectCarrier(page, stored + '<p>more</p>')
    await toRich(page)
    await caret(page, 'div + p + p')
    await page.keyboard.type('!')
    await expectCarrier(page, /<p>more!<\/p>$/)
    const value = await carrier(page)
    expect(value.split(`media:${KEY}`).length).toBe(5)
    expect(value.includes(`https://other.example/media/${KEY}`)).toBeTruthy()
  })
})

it('以标记形式粘贴或在代码框里敲入的 data: 图片会被上传', async () => {
  for (const enter of [
    async (page: Page) => {
      await caret(page, 'p')
      await transfer(page, 'paste', { html: `<p>x<img src="${DATA}"></p>` })
      // Jodit 粘贴 HTML 时先询问保留格式与否。
      await page
        .locator('.jodit-dialog button', { hasText: /keep/i })
        .click({ timeout: 2_000 })
        .catch(() => {})
    },
    async (page: Page) => {
      await toHtml(page)
      await insert(page, `<img src="${DATA}">`)
      await toRich(page)
    },
  ]) {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>' })),
      async (page, { uploads }) => {
        await enter(page)
        await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
        expect(uploads.length).toBe(1)
        expect(!(await carrier(page)).includes('data:')).toBeTruthy()
      },
      ok,
    )
  }
})

it('两种模式下加入的外站图片都按地址导入', async () => {
  const markup = `<img src="${EXTERNAL.replaceAll('&', '&amp;')}" alt="">`
  for (const enter of [
    async (page: Page) => {
      await caret(page, 'p')
      await transfer(page, 'paste', { html: markup })
      await page
        .locator('.jodit-dialog button', { hasText: /keep/i })
        .click({ timeout: 2_000 })
        .catch(() => {})
    },
    async (page: Page, imported: Sent['imported']) => {
      await toHtml(page)
      await insert(page, markup)
      await page.waitForTimeout(400)
      expect(imported.length, '敲到一半的地址不处理').toBe(0)
      await toRich(page)
    },
  ]) {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>' })),
      async (page, { imported }) => {
        await enter(page, imported)
        await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
        expect(imported.map((request) => request.url)).toStrictEqual([EXTERNAL])
        expect(decodeURIComponent(defined(imported[0]?.headers['x-kxed-upload-field'], '导入请求的字段头'))).toBe('field:body')
      },
      ok,
    )
  }
})

it('已经存进字段的外站图片，到保存表单时才导入', async () => {
  const stored = `<p>a</p><img src="${EXTERNAL.replaceAll('&', '&amp;')}" alt="">`
  await within(
    browser,
    formPage(field('body', { value: stored })),
    async (page, { imported, writes }) => {
      await toHtml(page)
      await toRich(page)
      await page.waitForTimeout(300)
      expect(imported.length).toBe(0)
      expect(await carrier(page)).toBe(stored)
      await save(page)
      await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
      expect(imported.length).toBe(1)
      expect(submitted(writes).length, '被拦下的保存没有发出').toBe(0)
      await save(page)
      expect(submitted(writes).length).toBe(1)
    },
    ok,
  )
})

it('上传进行中时拦住提交，传完才放行', async () => {
  const gate = Promise.withResolvers<void>()
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { writes }) => {
      await transfer(page, 'drop', { files: [file] })
      await page.locator('.kxed-richtext-status [role="status"]', { hasText: 'imageUploading' }).waitFor()
      await save(page)
      expect(submitted(writes).length).toBe(0)
      gate.resolve()
      await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
      await save(page)
      expect(submitted(writes).length).toBe(1)
    },
    {
      upload: async (route) => {
        await gate.promise
        return uploaded(KEY)(route)
      },
    },
  )
})

for (const mode of ['rich', 'html']) {
  it(`${mode} 模式下上传失败时拦住提交、显示原因，并可重试`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>' })),
      async (page, { writes, uploads }) => {
        if (mode === 'html') await toHtml(page)
        await transfer(page, 'drop', { files: [file] }, 'body', mode === 'html')
        await alertLine(page).filter({ hasText: 'unfinishedImages' }).waitFor()
        expect(await rows(page).textContent()).toMatch(/imageFailed.*quota full/)
        await save(page)
        expect(submitted(writes).length).toBe(0)
        await rows(page).locator('button', { hasText: 'retry' }).click()
        await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
        expect(uploads.length).toBe(2)
        await save(page)
        expect(submitted(writes).length).toBe(1)
      },
      { upload: (route, count) => (count === 1 ? rejected('quota full')(route) : uploaded(KEY)(route)), expected: /422/ },
    )
  })

  it(`${mode} 模式下导入失败后可以重试，也可以删掉那张图片`, async () => {
    const stored = `<p>a</p>`
    await within(
      browser,
      formPage(field('body', { value: stored })),
      async (page, { writes, imported }) => {
        await toHtml(page)
        await insert(page, `<img src="https://cdn.example.com/broken.png" alt="">`)
        await (mode === 'html' ? page.locator('#save').focus() : toRich(page))
        await alertLine(page).filter({ hasText: 'unfinishedImages' }).waitFor()
        expect(await rows(page).textContent()).toMatch(/imageFailed.*cannot reach/)
        await save(page)
        expect(submitted(writes).length).toBe(0)
        await rows(page).locator('button', { hasText: 'retry' }).click()
        await page.waitForFunction(() => document.querySelector<HTMLElement>('.kxed-richtext-image')?.dataset.state === 'failed')
        expect(imported.length).toBe(2)
        // 刚打过字时 Jodit 的同步还在节流，删掉的图片不能被当成新的外部图片再下载一次。
        if (mode === 'rich') await caret(page, 'p')
        await page.evaluate(
          (typing) => {
            for (const text of typing) window.defined(window.element<HTMLIFrameElement>('iframe').contentDocument).execCommand('insertText', false, text)
            window.defined(Array.from(document.querySelectorAll<HTMLElement>('.kxed-richtext-image button')).at(-1)).click()
            window.element('#save').click()
          },
          mode === 'rich' ? 'bc' : '',
        )
        await page.waitForFunction(() => !document.querySelector('.kxed-richtext-image'))
        await expectCarrier(page, mode === 'rich' ? '<p>abc</p>' : '<p>a</p>')
        await page.waitForTimeout(300)
        expect(imported.length).toBe(2)
        expect(submitted(writes).length).toBe(1)
      },
      { imports: rejected('cannot reach'), expected: /422/ },
    )
  })
}

it('类型或大小不符的文件，在发出任何请求前就被拒绝', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { imageMaxBytes: 8 } })), async (page, { uploads }) => {
    await transfer(page, 'drop', { files: [file] })
    await alertLine(page).filter({ hasText: 'tooLarge' }).waitFor()
    await transfer(page, 'drop', { files: [{ name: 'a.txt', type: 'text/plain', body: Buffer.from('a') }] })
    await alertLine(page).filter({ hasText: 'unsupported' }).waitFor()
    expect(uploads.length).toBe(0)
    expect(await carrier(page)).toBe('<p>a</p>')
  })
})

it('替换图片时，上传所选文件并换到原图的位置', async () => {
  const other = 'dev/articles/image/2.png'
  await within(
    browser,
    formPage(field('body', { value: `<p>a</p><img src="media:${KEY}" alt="keep">` })),
    async (page) => {
      await tab(page, 'rich').focus()
      const [chooser] = await Promise.all([page.waitForEvent('filechooser'), rows(page).locator('button', { hasText: 'replace' }).click()])
      await chooser.setFiles({ name: file.name, mimeType: file.type, buffer: PNG })
      await expectCarrier(page, `<p>a</p><img src="media:${other}" alt="keep">`)
    },
    { upload: uploaded(other), files: { [`/media/${other}`]: IMAGE_FILE } },
  )
})

it('在代码框敲完图片地址后立即提交，会被拦住', async () => {
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { writes }) => {
      await toHtml(page)
      await insert(page, `<img src="${EXTERNAL}">`)
      await page.evaluate(() => window.element('#save').click())
      await page.waitForTimeout(250)
      expect(submitted(writes).length).toBe(0)
      await expectCarrier(page, new RegExp(`src="media:${KEY}"`))
    },
    ok,
  )
})
