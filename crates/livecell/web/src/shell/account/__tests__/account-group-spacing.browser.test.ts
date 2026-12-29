import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const page = `
  <form class="kxed-account-form" style="width: 30rem">
    <h2 id="form-title">Password</h2>
    <div class="kxed-field" id="form-body"><input class="kxed-input"></div>
  </form>
  <section class="kxed-account-group" style="width: 30rem">
    <h2 class="kxed-account-group-title" id="group-title">Sign-in identifiers</h2>
    <dl class="kxed-infolist kxed-account-identifiers" id="group-body">
      <dt class="kxed-infolist-label">Username</dt><dd class="kxed-infolist-value">ada</dd>
    </dl>
  </section>`

it('只读账户分组的标题与列表间距和表单分组一致', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'components.css', 'infolist.css', 'account-form.css') },
    },
  })
  try {
    for (const width of [480, 240, 140]) {
      const box = await opened.page.evaluate((width) => {
        for (const root of document.querySelectorAll<HTMLElement>('.kxed-account-form,.kxed-account-group')) root.style.width = width + 'px'
        const gap = (title: string, body: string) => window.element('#' + body).getBoundingClientRect().top - window.element('#' + title).getBoundingClientRect().bottom
        const font = (id: string) => getComputedStyle(window.element('#' + id)).fontSize
        return {
          form: gap('form-title', 'form-body'),
          group: gap('group-title', 'group-body'),
          formFont: font('form-title'),
          groupFont: font('group-title'),
        }
      }, width)
      expect(box.group > 0, `标题贴住了列表: ${box.group}`).toBeTruthy()
      expect(Math.abs(box.group - box.form) <= 1, `分组间距 ${box.group}，表单间距 ${box.form}`).toBeTruthy()
      expect(box.groupFont).toBe(box.formFont)
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
