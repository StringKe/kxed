import type { Browser, Locator } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectAccessible } from '#tests/axe'
import { launchBrowser, openPage, styles } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const expectFocused = async (target: Locator) => await expect.poll(() => target.evaluate((element) => element === document.activeElement)).toBe(true)

const picker = (marks: string, value: string, panel: string) => `<div lang="en" class="kxed-date-picker" ${marks} x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
  <div class="kxed-input-wrap">
    <span id="f-label">Born</span>
    <button id="f" type="button" class="kxed-input kxed-date-input" aria-labelledby="f-label f-text" x-on:click="toggle()"><span id="f-text" class="kxed-date-input-text" data-kxed-date-text>${value}</span></button>
    <input type="text" hidden data-kxed-carrier value="${value}">
  </div>
  ${panel}
</div>`

const column = (part: string, label: string, values: string[], selected: string) =>
  `<div class="kxed-time-col-list" role="listbox" aria-label="${label}">${values.map((value) => `<button type="button" role="option" class="kxed-time-cell" data-kxed-time-part="${part}" data-kxed-time-value="${value}" aria-selected="${value === selected}" tabindex="${value === selected ? 0 : -1}">${value}</button>`).join('')}</div>`

it('时间面板打开即把焦点移进小时列，Esc 还原打开前的值并把焦点还给触发按钮', async () => {
  const panel = `<div class="kxed-picker-popup kxed-time-panel" role="dialog" aria-labelledby="f-label" x-show="open">${column('hour', 'Hours', ['09', '10'], '09')}${column('minute', 'Minutes', ['00', '30'], '00')}</div>`
  const opened = await openPage(browser, picker('data-livecell-time-picker data-kxed-time-mode="time"', '09:00', panel), { head: styles('input.css', 'datetime.css', 'time-picker.css') })
  try {
    const { page } = opened
    const trigger = page.getByRole('button', { name: 'Born 09:00' })
    await trigger.press('Enter')
    const hours = page.getByRole('dialog', { name: 'Born' }).getByRole('listbox', { name: 'Hours' })
    await expectFocused(hours.getByRole('option', { name: '09' }))
    await expectAccessible(page)

    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('Enter')
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('10:00')
    expect(await hours.getByRole('option', { selected: true }).textContent()).toBe('10')

    await page.keyboard.press('Escape')
    await expectFocused(trigger)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('09:00')
    expect(await page.locator('[data-kxed-date-text]').textContent()).toBe('09:00')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

it('日格名称是完整日期，今天标为当前日期，选中态在网格单元上，Esc 还原', async () => {
  const cell = (date: number) => {
    const iso = `2026-02-${date}`
    return `<td aria-selected="${date === 11}"><button type="button" class="kxed-calendar-day" data-kxed-date="${iso}" data-kxed-day="${iso}" tabindex="${date === 11 ? 0 : -1}">${date}</button></td>`
  }
  const panel = `<div class="kxed-calendar" data-kxed-calendar-view="day" role="dialog" aria-labelledby="f-label" x-show="open"><table class="kxed-calendar-grid" role="grid" aria-label="February 2026"><tbody><tr>${[10, 11, 12].map(cell).join('')}</tr></tbody></table></div>`
  const now = Date.UTC(2026, 1, 12, 12)
  const init = `window.Date = class extends Date {constructor(...args){super(...(args.length ? args : [${now}]))} static now(){ return ${now} }}`
  const opened = await openPage(browser, picker('data-livecell-date-picker', '2026-02-11', panel), { init })
  try {
    const { page } = opened
    const trigger = page.getByRole('button', { name: 'Born 2026-02-11' })
    await trigger.press('Enter')
    const grid = page.getByRole('dialog', { name: 'Born' }).getByRole('grid', { name: 'February 2026' })
    await expectFocused(grid.getByRole('button', { name: 'Wednesday, February 11, 2026' }))
    await expectAccessible(page)

    await page.keyboard.press('ArrowRight')
    const today = grid.getByRole('button', { name: 'Thursday, February 12, 2026' })
    await expectFocused(today)
    expect(await today.getAttribute('aria-current')).toBe('date')

    await page.keyboard.press('Enter')
    expect(await grid.getByRole('gridcell', { selected: true }).textContent()).toBe('12')

    await page.keyboard.press('Escape')
    await expectFocused(page.getByRole('button', { name: 'Born 2026-02-11' }))
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-11')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

it('区间只选了起点时按 Esc，两端、载体与按钮文字回到打开前', async () => {
  const cell = (date: number) => {
    const iso = `2026-02-${date}`
    return `<td aria-selected="false"><button type="button" class="kxed-calendar-day" data-kxed-range-date="${iso}" data-kxed-day="${iso}" tabindex="${date === 10 ? 0 : -1}">${date}</button></td>`
  }
  const body = `<div lang="en" class="kxed-date-picker" data-livecell-date-range data-kxed-range-month="2026-02" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
    <button type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span class="kxed-date-input-text"><span data-kxed-range-text="start">2026-02-11</span> to <span data-kxed-range-text="end">2026-02-12</span></span></button>
    <input type="text" hidden data-kxed-range-part="start" value="2026-02-11"><input type="text" hidden data-kxed-range-part="end" value="2026-02-12"><input type="text" hidden data-kxed-carrier value="2026-02-11/2026-02-12">
    <div class="kxed-calendar" data-kxed-calendar-view="day" role="dialog" aria-label="Stay" x-show="open"><table class="kxed-calendar-grid" role="grid"><tbody data-kxed-range-body><tr>${[10, 11, 12].map(cell).join('')}</tr></tbody></table></div>
  </div>`
  const opened = await openPage(browser, body)
  try {
    const { page } = opened
    const trigger = page.getByRole('button', { name: '2026-02-11 to 2026-02-12' })
    await trigger.press('Enter')
    await expectFocused(page.getByRole('button', { name: 'Tuesday, February 10, 2026' }))
    await page.keyboard.press('Enter')
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-10/')

    await page.keyboard.press('Escape')
    await expectFocused(trigger)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-11/2026-02-12')
    expect(await page.locator('input[data-kxed-range-part="end"]').inputValue()).toBe('2026-02-12')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
