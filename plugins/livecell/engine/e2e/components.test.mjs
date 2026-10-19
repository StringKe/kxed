import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, horizontalOverflow, launch, open, within } from './support.mjs'

// /components 上的 Rating、PinInput 与非就绪 widget：三种模式下无失败信号、无横向溢出、无 axe 违规，
// 再按可访问名找到每个控件与每块卡片的状态说明。
const [LIGHT] = MODES
const PATH = '/components'
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const mode of MODES) {
  test.concurrent(`${PATH} in ${mode.name} connects without errors, overflow or axe violations`, async () => {
    const opened = await open(browser, PATH, mode)
    try {
      assert.deepEqual(await opened.failures(), [])
      assert.ok((await horizontalOverflow(opened.page)) <= 0, `${PATH} scrolls horizontally at ${mode.viewport.width}px`)
      assert.deepEqual(await axe(opened.page), [])
    } finally {
      await opened.close()
    }
  })
}

function serverState(page) {
  return page.evaluate(() => JSON.parse(document.getElementById('component-state').textContent))
}

// 在测试进程里轮询服务端状态：字符串形式的 waitForFunction 要在页面里 eval，会被 script-src 'self' 拦下。
async function untilState(page, check, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const state = await serverState(page)
    if (check(state)) return state
    if (Date.now() > deadline) throw new Error(`#component-state never matched: ${JSON.stringify(state)}`)
    await page.waitForTimeout(50)
  }
}

test('rating stars are named radios, a click selects the score and the read-only rating is an image', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    // 名称默认按子串匹配，「5 / 5」会命中「1.5 / 5」，这里一律精确匹配。
    const radio = (name) => page.getByRole('radio', { name, exact: true })
    for (const score of [1, 2, 3, 4, 5]) {
      assert.equal(await radio(`${score} / 5`).count(), 2, `score ${score} exists in both editable ratings`)
    }
    assert.equal(await radio('2.5 / 5').isChecked(), true)
    assert.equal(await radio('Clear rating').count(), 1)
    assert.equal(await page.getByRole('img', { name: '4 / 5', exact: true }).count(), 1)
    await page.locator('label[for="score-3"]').click()
    assert.equal(await page.locator('#score-3').isChecked(), true)
    await untilState(page, (state) => state.score === '3')
  })
})

test('pin input cells are named by position and length inside a labelled group', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const code = page.getByRole('group', { name: 'Verification code', exact: true })
    assert.equal(await code.getByRole('textbox').count(), 6)
    for (let index = 1; index <= 6; index += 1) {
      assert.equal(await code.getByRole('textbox', { name: `Character ${index} of 6`, exact: true }).count(), 1)
    }
    const voucher = page.getByRole('group', { name: 'Voucher', exact: true })
    assert.equal(await voucher.getByRole('textbox', { name: 'Character 4 of 4', exact: true }).count(), 1)
  })
})

// 页面在 Asia/Shanghai 打开：过期卡片页脚的 10:42 UTC 由 runtime 改写成查看者时区的 18:42。
test('each widget card states its own reading without hiding its heading', async () => {
  const opened = await open(browser, PATH, { ...LIGHT, timezoneId: 'Asia/Shanghai' })
  await within(opened, async (page) => {
    const card = (heading) => page.locator('section.kxed-widget', { has: page.getByRole('heading', { name: heading, exact: true }) })
    const loading = card('Pending payouts')
    assert.equal(await loading.getAttribute('data-state'), 'loading')
    assert.equal(await loading.getAttribute('aria-busy'), 'true')
    assert.equal(await loading.getByRole('status').textContent(), 'Loading')
    assert.equal(await card('Refunds').getAttribute('data-state'), 'empty')
    assert.equal(await card('Refunds').locator('.kxed-widget-status').textContent(), 'No data')
    assert.equal(await card('Settlements').getByRole('alert').textContent(), 'Settlements are unavailable')
    assert.equal(await card('Payroll').getAttribute('data-state'), 'forbidden')
    assert.equal(await card('Archived orders').getAttribute('data-state'), 'not-found')
    const stale = card('Daily revenue')
    assert.equal(await stale.getAttribute('data-kxed-stale'), 'true')
    assert.equal(await stale.locator('.kxed-stat-value').textContent(), '$1,380.00')
    const updated = stale.locator('.kxed-widget-updated time')
    assert.equal(await updated.getAttribute('datetime'), '2026-10-19T10:42Z')
    assert.equal(await stale.locator('.kxed-widget-updated').textContent(), 'May be out of date; updated 2026-10-19 18:42 GMT+8')
  })
})

// /users 的 Joined 列是 `DateColumn::viewer_time_zone` 加 `date_only`：UTC 20:30 在两个时区落在不同的日期，翻页 morph 之后照样改写。
test('a viewer time zone date column shows the calendar date of the browser time zone', async () => {
  const joined = (page, instant) => page.locator(`.kxed-table time[datetime="${instant}"]`)
  await within(await open(browser, '/users', { ...LIGHT, timezoneId: 'Asia/Shanghai' }), async (page) => {
    assert.equal(await joined(page, '2026-09-01T20:30:00Z').textContent(), '2026-09-02')
    await page.locator('a[rel="next"]').first().click()
    await page.waitForFunction(() => document.querySelector('.kxed-table time[datetime="2026-09-06T20:30:00Z"]')?.textContent === '2026-09-07')
  })
  await within(await open(browser, '/users', { ...LIGHT, timezoneId: 'UTC' }), async (page) => {
    assert.equal(await joined(page, '2026-09-01T20:30:00Z').textContent(), '2026-09-01')
  })
})
