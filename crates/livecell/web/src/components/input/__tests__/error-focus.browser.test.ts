import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { expectAccessible } from '#tests/axe'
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

const field = (control: string) => `<div class="kxed-field">${control}<p class="kxed-error" role="alert">必须修改</p></div>`
const body = [
  field('<div class="kxed-picker-root"><div class="kxed-input kxed-select-trigger" role="combobox" aria-label="角色" aria-expanded="false" tabindex="0">管理员</div></div>'),
  field('<div class="kxed-input-wrap"><button type="button" class="kxed-input kxed-date-input">2026-01-01</button></div>'),
  field('<div class="kxed-input-wrap"><input class="kxed-input" aria-label="编码" value="A1" readonly></div>'),
  field('<select class="kxed-select" aria-label="类型"><option>甲</option></select>'),
].join('')

it('出错字段用键盘聚焦时，下拉、日期与只读框都有焦点环', async () => {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'input.css') } },
  })
  try {
    const { page } = opened
    await expectAccessible(page)
    const targets = [page.getByRole('combobox', { name: '角色' }), page.getByRole('button', { name: '2026-01-01' }), page.getByRole('textbox', { name: '编码' }), page.getByRole('combobox', { name: '类型' })]
    for (const target of targets) {
      await page.keyboard.press('Tab')
      const state = await target.evaluate((element) => {
        const box = element.closest('.kxed-input-wrap') ?? element
        return { focused: document.activeElement === element, outline: getComputedStyle(box).outlineStyle }
      })
      expect(state, await target.evaluate((element) => element.outerHTML)).toStrictEqual({ focused: true, outline: 'solid' })
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
