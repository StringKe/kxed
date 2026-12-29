import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = ['tokens', 'tokens-components', 'livecell', 'components'].map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('强制色模式下键盘焦点、选中页签与开关滑块仍可辨认', async () => {
  const body = '<div role="tablist"><button type="button" role="tab" aria-selected="true">one</button><button type="button" role="tab" aria-selected="false">two</button></div>' + '<input type="checkbox" role="switch" class="kxed-toggle" aria-label="enabled">'
  const opened = await openPage(browser, body, { head: `<style>${STYLE}</style>` })
  const { page } = opened
  try {
    await page.emulateMedia({ forcedColors: 'active' })
    const outline = (name: string) => page.getByRole('tab', { name }).evaluate((node) => getComputedStyle(node).outlineStyle)
    expect(await outline('one')).toBe('solid')
    expect(await outline('two')).toBe('none')
    await page.keyboard.press('Tab')
    await page.keyboard.press('Tab')
    expect(await outline('two')).toBe('solid')
    const thumb = await page.getByRole('switch', { name: 'enabled' }).evaluate((node) => {
      const style = getComputedStyle(node, '::after')
      return [style.backgroundImage, style.backgroundColor]
    })
    expect(thumb[0]).toBe('none')
    expect(thumb[1]).not.toBe('rgba(0, 0, 0, 0)')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
