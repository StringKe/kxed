import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const day = (date: number) => {
  const iso = `2026-02-${date}`
  return `<td><button type="button" class="kxed-calendar-day" data-kxed-range-date="${iso}" data-kxed-day="${iso}" aria-selected="false" tabindex="${date === 10 ? 0 : -1}">${date}</button></td>`
}
const body = `<div lang="en" class="kxed-date-picker" data-livecell-date-range data-kxed-range-month="2026-02">
  <input type="text" hidden data-kxed-range-part="start"><input type="text" hidden data-kxed-range-part="end"><input type="text" hidden data-kxed-carrier>
  <div class="kxed-calendar kxed-range-calendar" data-kxed-calendar-view="day">
    <table class="kxed-calendar-grid"><tbody data-kxed-range-body><tr>${[10, 11, 12].map(day).join('')}</tr></tbody></table>
    <p role="status" data-kxed-range-status="请选择结束日期"></p>
  </div>
</div>`

it('键盘选区间：选完起点有状态提示，预览跟随焦点，选完终点提示清掉', async () => {
  const opened = await openPage(browser, body)
  try {
    const { page } = opened
    const weekdays: Record<string, string> = { '11': 'Wednesday', '12': 'Thursday' }
    const button = (date: string) => page.getByRole('button', { name: `${weekdays[date]}, February ${date}, 2026`, exact: true })
    const status = page.getByRole('status')
    expect(await status.textContent()).toBe('')

    await page.keyboard.press('Tab')
    await page.keyboard.press('Enter')
    expect(await status.textContent()).toBe('请选择结束日期')

    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('ArrowRight')
    expect(await button('11').getAttribute('data-kxed-in-range')).toBe('true')
    expect(await button('12').getAttribute('data-kxed-range-edge')).toBe('end')

    await page.keyboard.press('ArrowLeft')
    expect(await button('12').getAttribute('data-kxed-range-edge')).toBeNull()
    expect(await button('11').getAttribute('data-kxed-range-edge')).toBe('end')

    await page.keyboard.press('Enter')
    expect(await status.textContent()).toBe('')
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-10/2026-02-11')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
