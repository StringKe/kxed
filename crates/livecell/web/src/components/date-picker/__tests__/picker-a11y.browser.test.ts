import type { Browser, Locator, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectAccessible } from '#tests/axe'
import { expectReached, launchBrowser, openPage, styles } from '#tests/real-browser'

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

it('时间面板打开即把焦点移进小时列，按 Esc 与点面板外都保留已选时刻，按 Esc 后焦点还给触发按钮', async () => {
  const panel = `<div class="kxed-picker-popup kxed-time-panel" role="dialog" aria-labelledby="f-label" x-show="open">${column('hour', 'Hours', ['09', '10'], '09')}${column('minute', 'Minutes', ['00', '30'], '00')}</div>`
  const opened = await openPage(browser, picker('data-livecell-time-picker data-kxed-time-mode="time"', '09:00', panel) + '<p id="outside" style="margin-top: 400px">outside</p>', { head: styles('input.css', 'datetime.css', 'time-picker.css') })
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
    const changed = page.getByRole('button', { name: 'Born 10:00' })
    await expectFocused(changed)
    await expectReached(page, '.kxed-time-panel', false)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('10:00')

    await changed.press('Enter')
    await page.getByRole('option', { name: '30' }).click()
    await page.locator('#outside').click()
    await expectReached(page, '.kxed-time-panel', false)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('10:30')
    expect(await page.locator('[data-kxed-date-text]').textContent()).toBe('10:30')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

it('日格名称是完整日期，今天标为当前日期，选中态在网格单元上，按 Esc 保留已选日期', async () => {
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
    await expectFocused(page.getByRole('button', { name: 'Born 2026-02-12' }))
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-12')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

const openDateTime = (wrap = (field: string) => field) => {
  const cell = (date: number) => {
    const iso = `2026-02-${date}`
    return `<td aria-selected="false"><button type="button" class="kxed-calendar-day" data-kxed-date="${iso}" data-kxed-day="${iso}" data-livecell-label="${iso}T00:00" data-livecell-click="$field.date" data-livecell-params='["at","${iso}","00:00"]' tabindex="${date === 10 ? 0 : -1}">${date}</button></td>`
  }
  const panel = `<div class="kxed-calendar" data-kxed-calendar-view="day" role="dialog" aria-labelledby="f-label" x-show="open"><table class="kxed-calendar-grid" role="grid" aria-label="February 2026"><tbody><tr>${[10, 11, 12].map(cell).join('')}</tr></tbody></table>${column('hour', 'Hours', ['05', '06'], '')}</div>`
  const field = picker('data-livecell-date-picker data-livecell-time-picker data-kxed-time-mode="datetime"', '', panel).replace('data-kxed-date-text>', 'data-kxed-date-text><span class="kxed-date-input-placeholder">Pick</span>').replace('data-kxed-carrier', 'data-kxed-carrier data-livecell-bind="field:at"')
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">${wrap(field)}<p id="outside">outside</p><button type="button" data-livecell-click="save">Save</button><script type="application/json" data-livecell-local>["at"]</script></main>`
  return openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) } } })
}

it('日期时间点日期后按钮立即回显、所选格带选中语义，点面板外与按 Esc 关闭都保留', async () => {
  const opened = await openDateTime()
  try {
    const { page } = opened
    const grid = page.getByRole('grid', { name: 'February 2026', includeHidden: true })
    const chosen = () => grid.getByRole('gridcell', { selected: true, includeHidden: true }).allTextContents()
    const carrier = page.locator('input[data-kxed-carrier]')
    await page.getByRole('button', { name: 'Born Pick' }).click()
    await grid.getByRole('button', { name: 'Wednesday, February 11, 2026' }).click()
    const trigger = page.getByRole('button', { name: 'Born 2026-02-11 00:00' })
    expect(await trigger.count()).toBe(1)
    expect(await chosen()).toStrictEqual(['11'])

    await page.getByRole('option', { name: '05' }).click()
    await page.locator('#outside').click()
    await expectReached(page, '.kxed-calendar', false)
    expect(await carrier.inputValue()).toBe('2026-02-11T05:00')
    expect(await chosen()).toStrictEqual(['11'])

    await page.getByRole('button', { name: 'Born 2026-02-11 05:00' }).click()
    await grid.getByRole('button', { name: 'Thursday, February 12, 2026' }).click()
    expect(await page.getByRole('button', { name: 'Born 2026-02-12 05:00' }).count()).toBe(1)
    expect(await chosen()).toStrictEqual(['12'])
    await page.keyboard.press('Escape')
    await expectFocused(page.getByRole('button', { name: 'Born 2026-02-12 05:00' }))
    await expectReached(page, '.kxed-calendar', false)
    expect(await carrier.inputValue()).toBe('2026-02-12T05:00')
    expect(await chosen()).toStrictEqual(['12'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

// 点保存并取回随它送出的字段更新。
async function submitted(page: Page) {
  const [request] = await Promise.all([page.waitForRequest((sent) => sent.method() === 'POST'), page.getByRole('button', { name: 'Save' }).click()])
  const { updates }: { updates: unknown } = request.postDataJSON()
  return updates
}

const updateElsewhere = (page: Page) => page.evaluate(() => window.kxedHooks.morph('p', window.element('#outside'), '<p id="outside">updated</p>'))

it('日期时间选日期再选时刻后，页面别处更新不把时刻打回零点', async () => {
  const opened = await openDateTime()
  try {
    const { page } = opened
    await page.getByRole('button', { name: 'Born Pick' }).click()
    await page.getByRole('button', { name: 'Wednesday, February 11, 2026' }).click()
    await page.getByRole('option', { name: '05' }).click()
    await updateElsewhere(page)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-11T05:00')
    expect(await page.locator('[data-kxed-date-text]').textContent()).toBe('2026-02-11 05:00')

    await page.locator('#outside').click()
    await expectReached(page, '.kxed-calendar', false)
    expect(await submitted(page)).toStrictEqual([{ path: 'field:at', value: '2026-02-11T05:00' }])
  } finally {
    await opened.close()
  }
}, 30_000)

it('日期时间按 Esc 收起后，页面别处更新不丢已选的值，提交送出它', async () => {
  const opened = await openDateTime()
  try {
    const { page } = opened
    await page.getByRole('button', { name: 'Born Pick' }).click()
    await page.getByRole('button', { name: 'Wednesday, February 11, 2026' }).click()
    await page.keyboard.press('Escape')
    await expectFocused(page.getByRole('button', { name: 'Born 2026-02-11 00:00' }))
    await updateElsewhere(page)
    expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-11T00:00')
    expect(await page.locator('[data-kxed-date-text]').textContent()).toBe('2026-02-11 00:00')
    expect(await submitted(page)).toStrictEqual([{ path: 'field:at', value: '2026-02-11T00:00' }])
  } finally {
    await opened.close()
  }
}, 30_000)

it('弹窗里的日期时间面板开着时按 Esc 只收起面板，再按一次才关弹窗', async () => {
  const opened = await openDateTime((field) => `<div x-data="kxedDisclosure({open:true, trigger:'dt', panel:'dp'})" x-on:keydown.escape.window="escape($event)"><button type="button" x-ref="dt">Edit</button><div id="dialog" role="dialog" aria-label="Edit" x-ref="dp" x-show="open">${field}</div></div>`)
  try {
    const { page } = opened
    await page.getByRole('button', { name: 'Born Pick' }).click()
    await page.getByRole('button', { name: 'Wednesday, February 11, 2026' }).click()
    await page.keyboard.press('Escape')
    await expectReached(page, '.kxed-calendar', false)
    await expectFocused(page.getByRole('button', { name: 'Born 2026-02-11 00:00' }))
    await expectReached(page, '#dialog', true)
    await page.keyboard.press('Escape')
    await expectReached(page, '#dialog', false)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)

it.each([
  ['按 Esc', (page: Page) => page.keyboard.press('Escape')],
  ['点面板外', (page: Page) => page.locator('#outside').click()],
])(
  '区间只选了起点时%s收起，两端、载体与按钮文字回到打开前',
  async (_name, leave) => {
    const cell = (date: number) => {
      const iso = `2026-02-${date}`
      return `<td aria-selected="false"><button type="button" class="kxed-calendar-day" data-kxed-range-date="${iso}" data-kxed-day="${iso}" tabindex="${date === 10 ? 0 : -1}">${date}</button></td>`
    }
    const body = `<div lang="en" class="kxed-date-picker" data-livecell-date-range data-kxed-range-month="2026-02" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
    <button type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span class="kxed-date-input-text"><span data-kxed-range-text="start">2026-02-11</span> to <span data-kxed-range-text="end">2026-02-12</span></span></button>
    <input type="text" hidden data-kxed-range-part="start" value="2026-02-11"><input type="text" hidden data-kxed-range-part="end" value="2026-02-12"><input type="text" hidden data-kxed-carrier value="2026-02-11/2026-02-12">
    <div class="kxed-calendar" data-kxed-calendar-view="day" role="dialog" aria-label="Stay" x-show="open"><table class="kxed-calendar-grid" role="grid"><tbody data-kxed-range-body><tr>${[10, 11, 12].map(cell).join('')}</tr></tbody></table></div>
  </div><p id="outside">outside</p>`
    const opened = await openPage(browser, body)
    try {
      const { page } = opened
      const trigger = page.getByRole('button', { name: '2026-02-11 to 2026-02-12' })
      await trigger.press('Enter')
      await expectFocused(page.getByRole('button', { name: 'Tuesday, February 10, 2026' }))
      await page.keyboard.press('Enter')
      expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-10/')

      await leave(page)
      await expectReached(page, '.kxed-calendar', false)
      await expectFocused(trigger)
      expect(await page.locator('input[data-kxed-carrier]').inputValue()).toBe('2026-02-11/2026-02-12')
      expect(await page.locator('input[data-kxed-range-part="end"]').inputValue()).toBe('2026-02-12')
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  },
  30_000,
)
