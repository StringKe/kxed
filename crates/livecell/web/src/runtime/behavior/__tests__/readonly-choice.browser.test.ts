import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, expectReached, launchBrowser, openPage } from '#tests/real-browser'

// 只读的勾选与单选保持可聚焦，读得到选中值，键盘与点击改不动。
let browser: Browser
let themeScript: string
beforeAll(async () => {
  browser = await launchBrowser()
  themeScript = await bundle('src/entries/theme.ts')
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it('只读的复选框与单选组可聚焦可读，空格、方向键和点标签都不改值', async () => {
  const radio = (id: string, state: string) => `<label for="${id}">${id}</label><input type="radio" id="${id}" name="tier" data-kxed-readonly="true"${state}>`
  const { page, failures, close } = await openPage(
    browser,
    `<input type="checkbox" id="agree" aria-label="agree" data-kxed-readonly="true" aria-readonly="true" checked>
    <div role="radiogroup" aria-label="tier" aria-readonly="true">${radio('gold', ' checked')}${radio('silver', '')}</div>`,
    { runtime: false, head: '<script src="/theme.js"></script>', files: { '/theme.js': { type: 'text/javascript', body: themeScript } } },
  )
  try {
    const agree = page.getByRole('checkbox', { name: 'agree' })
    const gold = page.getByRole('radio', { name: 'gold' })
    const silver = page.getByRole('radio', { name: 'silver' })
    await page.keyboard.press('Tab')
    await expectReached(page, '', 'agree')
    await page.keyboard.press('Space')
    expect(await agree.isChecked()).toBe(true)
    await page.keyboard.press('Tab')
    await expectReached(page, '', 'gold')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'silver')
    await page.keyboard.press('Space')
    await page.locator('label[for="silver"]').click()
    expect([await gold.isChecked(), await silver.isChecked()]).toStrictEqual([true, false])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
