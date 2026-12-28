import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { aceValue, alertLine, carrier, carries, caret, editable, field, formPage, IMAGE_FILE, PNG, rows, tab, toHtml, toolButton, toRich, transfer, uploaded, within } from './support/richtext-page.mjs'

let browser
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
const rejected = (message) => (route) => route.fulfill({ status: 422, json: { error: 'rejected', message } })

const save = async (page) => {
  await page.click('#save')
  await page.waitForTimeout(250)
}
const submitted = (writes) => writes.filter((write) => write.calls?.length)

// 代码框里的光标处插入，与用户敲字、粘贴文字产生的改动相同。
const insert = (page, text) =>
  page.evaluate((added) => {
    const { editor } = document.querySelector('.ace_editor').env
    editor.focus()
    editor.navigateFileEnd()
    editor.insert(added)
  }, text)

const ENTRIES = {
  'paste in the editor': async (page) => {
    await caret(page, 'p')
    await page.evaluate(() => document.querySelector('iframe').contentDocument.getSelection().collapseToEnd())
    await transfer(page, 'paste', { files: [file] })
  },
  'drop in the editor': async (page) => transfer(page, 'drop', { files: [file] }),
  'choose in the image dialog': async (page) => {
    await caret(page, 'p')
    await toolButton(page, 'image').click()
    await page.locator('.jodit-popup input[type="file"]').setInputFiles({ name: file.name, mimeType: file.type, buffer: PNG })
  },
  'paste in the code box': async (page) => {
    await toHtml(page)
    await insert(page, '')
    await transfer(page, 'paste', { files: [file] }, 'body', true)
  },
  'drop in the code box': async (page) => {
    await toHtml(page)
    await insert(page, '')
    await transfer(page, 'drop', { files: [file] }, 'body', true)
  },
}

for (const [entry, add] of Object.entries(ENTRIES)) {
  test(`${entry}: the file is uploaded once and stored as media:<key>`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>text</p>' })),
      async (page, { uploads, writes }) => {
        await add(page)
        await carries(page, new RegExp(`<img src="media:${KEY}" alt="">`))
        assert.equal(uploads.length, 1)
        assert.equal(decodeURIComponent(uploads[0]['x-kxed-upload-field']), 'field:body')
        assert.ok(!(await carrier(page)).includes('data:'))
        assert.equal(await rows(page).getAttribute('data-state'), 'ready')
        await save(page)
        assert.equal(submitted(writes).length, 1)
      },
      ok,
    )
  })
}

test('an image moves between media:<key> in storage and the real address in both editors without drift', async () => {
  const stored = `<div style="background: url('media:${KEY}')"><img src="media:${KEY}" srcset="media:${KEY} 1x, media:${KEY} 2x" alt=""></div><p><a href="https://other.example/media/${KEY}">out</a></p>`
  await within(browser, formPage(field('body', { value: stored })), async (page) => {
    assert.equal(await editable(page).locator('img').getAttribute('src'), SHOWN)
    await toHtml(page)
    const shown = await aceValue(page)
    assert.equal(shown, stored.replaceAll(`media:${KEY}`, SHOWN).replace(`https://other.example${SHOWN}`, `https://other.example/media/${KEY}`))
    await insert(page, '<p>more</p>')
    await carries(page, stored + '<p>more</p>')
    await toRich(page)
    await caret(page, 'div + p + p')
    await page.keyboard.type('!')
    await carries(page, /<p>more!<\/p>$/)
    const value = await carrier(page)
    assert.equal(value.split(`media:${KEY}`).length, 5)
    assert.ok(value.includes(`https://other.example/media/${KEY}`))
  })
})

test('data: images pasted as markup or typed into the code box are uploaded', async () => {
  for (const enter of [
    async (page) => {
      await caret(page, 'p')
      await transfer(page, 'paste', { html: `<p>x<img src="${DATA}"></p>` })
      // Jodit 粘贴 HTML 时先询问保留格式与否。
      await page
        .locator('.jodit-dialog button', { hasText: /keep/i })
        .click({ timeout: 2_000 })
        .catch(() => {})
    },
    async (page) => {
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
        await carries(page, new RegExp(`src="media:${KEY}"`))
        assert.equal(uploads.length, 1)
        assert.ok(!(await carrier(page)).includes('data:'))
      },
      ok,
    )
  }
})

test('external images are imported by address from either mode', async () => {
  const markup = `<img src="${EXTERNAL.replaceAll('&', '&amp;')}" alt="">`
  for (const enter of [
    async (page) => {
      await caret(page, 'p')
      await transfer(page, 'paste', { html: markup })
      await page
        .locator('.jodit-dialog button', { hasText: /keep/i })
        .click({ timeout: 2_000 })
        .catch(() => {})
    },
    async (page, imported) => {
      await toHtml(page)
      await insert(page, markup)
      await page.waitForTimeout(400)
      assert.equal(imported.length, 0, 'a half typed address is left alone')
      await toRich(page)
    },
  ]) {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>' })),
      async (page, { imported }) => {
        await enter(page, imported)
        await carries(page, new RegExp(`src="media:${KEY}"`))
        assert.deepEqual(
          imported.map((request) => request.url),
          [EXTERNAL],
        )
        assert.equal(decodeURIComponent(imported[0].headers['x-kxed-upload-field']), 'field:body')
      },
      ok,
    )
  }
})

test('an external image that was already stored is only imported when the form is saved', async () => {
  const stored = `<p>a</p><img src="${EXTERNAL.replaceAll('&', '&amp;')}" alt="">`
  await within(
    browser,
    formPage(field('body', { value: stored })),
    async (page, { imported, writes }) => {
      await toHtml(page)
      await toRich(page)
      await page.waitForTimeout(300)
      assert.equal(imported.length, 0)
      assert.equal(await carrier(page), stored)
      await save(page)
      await carries(page, new RegExp(`src="media:${KEY}"`))
      assert.equal(imported.length, 1)
      assert.equal(submitted(writes).length, 0, 'the blocked save did not go out')
      await save(page)
      assert.equal(submitted(writes).length, 1)
    },
    ok,
  )
})

test('a running upload holds the submit until it lands', async () => {
  const gate = Promise.withResolvers()
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { writes }) => {
      await transfer(page, 'drop', { files: [file] })
      await page.locator('.kxed-richtext-status [role="status"]', { hasText: 'imageUploading' }).waitFor()
      await save(page)
      assert.equal(submitted(writes).length, 0)
      gate.resolve()
      await carries(page, new RegExp(`src="media:${KEY}"`))
      await save(page)
      assert.equal(submitted(writes).length, 1)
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
  test(`${mode} mode: a failed upload holds the submit, shows the reason and can be retried`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>' })),
      async (page, { writes, uploads }) => {
        if (mode === 'html') await toHtml(page)
        await transfer(page, 'drop', { files: [file] }, 'body', mode === 'html')
        await alertLine(page).filter({ hasText: 'unfinishedImages' }).waitFor()
        assert.match(await rows(page).textContent(), /imageFailed.*quota full/)
        await save(page)
        assert.equal(submitted(writes).length, 0)
        await rows(page).locator('button', { hasText: 'retry' }).click()
        await carries(page, new RegExp(`src="media:${KEY}"`))
        assert.equal(uploads.length, 2)
        await save(page)
        assert.equal(submitted(writes).length, 1)
      },
      { upload: (route, count) => (count === 1 ? rejected('quota full')(route) : uploaded(KEY)(route)), expected: /422/ },
    )
  })

  test(`${mode} mode: a failed import can be retried or its image removed`, async () => {
    const stored = `<p>a</p>`
    await within(
      browser,
      formPage(field('body', { value: stored })),
      async (page, { writes, imported }) => {
        await toHtml(page)
        await insert(page, `<img src="https://cdn.example.com/broken.png" alt="">`)
        await (mode === 'html' ? page.locator('#save').focus() : toRich(page))
        await alertLine(page).filter({ hasText: 'unfinishedImages' }).waitFor()
        assert.match(await rows(page).textContent(), /imageFailed.*cannot reach/)
        await save(page)
        assert.equal(submitted(writes).length, 0)
        await rows(page).locator('button', { hasText: 'retry' }).click()
        await page.waitForFunction(() => document.querySelector('.kxed-richtext-image')?.dataset.state === 'failed')
        assert.equal(imported.length, 2)
        // 刚打过字时 Jodit 的同步还在节流，删掉的图片不能被当成新的外部图片再下载一次。
        if (mode === 'rich') await caret(page, 'p')
        await page.evaluate(
          (typing) => {
            for (const text of typing) document.querySelector('iframe').contentDocument.execCommand('insertText', false, text)
            Array.from(document.querySelectorAll('.kxed-richtext-image button')).at(-1).click()
            document.getElementById('save').click()
          },
          mode === 'rich' ? 'bc' : '',
        )
        await page.waitForFunction(() => !document.querySelector('.kxed-richtext-image'))
        await carries(page, mode === 'rich' ? '<p>abc</p>' : '<p>a</p>')
        await page.waitForTimeout(300)
        assert.equal(imported.length, 2)
        assert.equal(submitted(writes).length, 1)
      },
      { imports: rejected('cannot reach'), expected: /422/ },
    )
  })
}

test('files of the wrong type or size are refused before any request', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { imageMaxBytes: 8 } })), async (page, { uploads }) => {
    await transfer(page, 'drop', { files: [file] })
    await alertLine(page).filter({ hasText: 'tooLarge' }).waitFor()
    await transfer(page, 'drop', { files: [{ name: 'a.txt', type: 'text/plain', body: Buffer.from('a') }] })
    await alertLine(page).filter({ hasText: 'unsupported' }).waitFor()
    assert.equal(uploads.length, 0)
    assert.equal(await carrier(page), '<p>a</p>')
  })
})

test('replacing an image uploads the chosen file in its place', async () => {
  const other = 'dev/articles/image/2.png'
  await within(
    browser,
    formPage(field('body', { value: `<p>a</p><img src="media:${KEY}" alt="keep">` })),
    async (page) => {
      await tab(page, 'rich').focus()
      const [chooser] = await Promise.all([page.waitForEvent('filechooser'), rows(page).locator('button', { hasText: 'replace' }).click()])
      await chooser.setFiles({ name: file.name, mimeType: file.type, buffer: PNG })
      await carries(page, `<p>a</p><img src="media:${other}" alt="keep">`)
    },
    { upload: uploaded(other), files: { [`/media/${other}`]: IMAGE_FILE } },
  )
})

test('a submit right after an address is typed into the code box is held', async () => {
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page, { writes }) => {
      await toHtml(page)
      await insert(page, `<img src="${EXTERNAL}">`)
      await page.evaluate(() => document.getElementById('save').click())
      await page.waitForTimeout(250)
      assert.equal(submitted(writes).length, 0)
      await carries(page, new RegExp(`src="media:${KEY}"`))
    },
    ok,
  )
})
