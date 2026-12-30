import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { bundle, expectReached, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const entry = await bundle('tests/support/local-first-entry.ts')
  const opened = await openPage(browser, body, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  try {
    await opened.page.waitForFunction(() => window.kxedLocal !== undefined)
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const calls = (page: Page) => page.evaluate(() => window.kxedLocal.calls.map((call) => call.target))
const focused = (page: Page) => page.evaluate(() => document.activeElement?.id)
const settle = (page: Page) => page.evaluate(() => window.element('#status').removeAttribute('data-kxed-pending'))

const form = (attributes: string, buttons: string) => `<form ${attributes}><p id="status" tabindex="-1" data-kxed-pending>uploading</p>${buttons}</form>`

it('表单提交等待挂起元素，结束后才发出', async () => {
  const body = form('data-livecell-submit="save"', '<button id="go" type="submit">go</button>')
  await within(body, async (page) => {
    await page.click('#go')
    expect(await calls(page)).toStrictEqual([])
    expect(await focused(page)).toBe('status')
    await settle(page)
    await page.click('#go')
    expect(await calls(page)).toStrictEqual(['save'])
  })
})

it('挂起元素在未选中的页签里时，先展开页签再聚焦它', async () => {
  const body = `<form data-livecell-submit="save" x-data="{open:false}">
    <button id="tab" type="button" role="tab" x-on:click="open = true">zh</button>
    <section role="tabpanel" aria-labelledby="tab" x-show="open"><p id="status" tabindex="-1" data-kxed-pending>uploading</p></section>
    <button id="go" type="submit">go</button>
  </form>`
  await within(body, async (page) => {
    await page.locator('#status').waitFor({ state: 'hidden' })
    await page.click('#go')
    await expectReached(page, '', 'status')
    expect(await calls(page)).toStrictEqual([])
  })
})

it('挂起元素在收起的 details 里时，先展开再聚焦它', async () => {
  const body = `<form data-livecell-submit="save">
    <details id="section"><summary>Attachments</summary><p id="status" tabindex="-1" data-kxed-pending>uploading</p></details>
    <button id="go" type="submit">go</button>
  </form>`
  await within(body, async (page) => {
    await page.click('#go')
    await expectReached(page, '', 'status')
    expect(await page.evaluate(() => window.element<HTMLDetailsElement>('#section').open)).toBe(true)
    expect(await calls(page)).toStrictEqual([])
  })
})

it('会校验表单的操作被挡住，其他点击与其他表单照常发出', async () => {
  const other = '<form data-livecell-submit="search"><button id="search" type="submit">search</button></form>'
  const body = form('', '<button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button><button id="preview" type="button" data-livecell-click="preview">preview</button>') + other
  await within(body, async (page) => {
    await page.click('#save')
    expect(await calls(page)).toStrictEqual([])
    expect(await focused(page)).toBe('status')
    await page.click('#preview')
    await page.click('#search')
    expect(await calls(page)).toStrictEqual(['preview', 'search'])
    await settle(page)
    await page.click('#save')
    expect(await calls(page)).toStrictEqual(['preview', 'search', 'save'])
  })
})

it('向导换步只等文件上传，其他挂起不拦', async () => {
  const back = '<button id="back" type="button" data-livecell-click="back" data-kxed-await-upload>back</button>'
  const body = `<form><p data-kxed-pending>too long</p><div class="kxed-file-upload"><div id="status" tabindex="-1" data-kxed-pending>uploading</div></div>${back}</form>`
  await within(body, async (page) => {
    await page.click('#back')
    expect(await calls(page)).toStrictEqual([])
    expect(await focused(page)).toBe('status')
    await settle(page)
    await page.click('#back')
    expect(await calls(page)).toStrictEqual(['back'])
  })
})

it('必填的隐藏载体出错时，焦点落到展示错误状态的编辑区', async () => {
  const rules = JSON.stringify([{ rule: 'required', message: 'Body required' }])
  const body = `<form>
    <div data-livecell-field>
      <button id="bold" type="button">B</button>
      <div id="editor" contenteditable="true" data-livecell-invalid-for="body"></div>
      <input id="body" type="hidden" data-livecell-bind="field:body" data-livecell-rules='${rules}'>
      <p id="body-error" data-livecell-error-for="body" hidden></p>
    </div>
    <button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button>
  </form>`
  await within(body, async (page) => {
    await page.click('#save')
    expect(await calls(page)).toStrictEqual([])
    expect(await page.textContent('#body-error')).toBe('Body required')
    expect(await focused(page)).toBe('editor')
    await page.evaluate(() => {
      const carrier = window.element<HTMLInputElement>('#body')
      carrier.value = '<p>a</p>'
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await page.click('#save')
    expect(await calls(page)).toStrictEqual(['save'])
  })
})
