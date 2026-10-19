import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, horizontalOverflow, launch, open, within } from './support.mjs'

// /components 上的 Rating、PinInput、TreeSelect（含多选已选项）、Chip、Repeater、锁定字段、JsonView 与非就绪 widget：三种模式下无失败信号、无横向溢出、无 axe 违规，
// 再按可访问名、计算样式与过渡核对每个控件与每块卡片。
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

// 把 token 解析成计算后的颜色，与控件的计算边框色同一种写法比较。
function tokenColor(page, token) {
  return page.evaluate((name) => {
    const probe = document.body.appendChild(document.createElement('span'))
    probe.style.color = `var(${name})`
    const color = getComputedStyle(probe).color
    probe.remove()
    return color
  }, token)
}

const computed = (locator, property) => locator.evaluate((element, name) => getComputedStyle(element).getPropertyValue(name), property)

test('tree select triggers share the input shell: tier heights, a 1px border, primary focus and danger when invalid', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    for (const [name, height] of [
      ['region_sm', 30],
      ['region_md', 36],
      ['region_lg', 42],
    ]) {
      const trigger = page.locator(`#${name}`)
      assert.equal(await trigger.evaluate((element) => element.getBoundingClientRect().height), height, `${name} height`)
      assert.equal(await computed(trigger, 'border-top-width'), '1px')
      assert.equal(await computed(trigger, 'border-top-style'), 'solid')
    }
    const trigger = page.locator('#region_md')
    await trigger.focus()
    // 边框色带过渡，聚焦后立刻读到的是过渡起点。
    await trigger.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
    assert.equal(await computed(trigger, 'border-top-color'), await tokenColor(page, '--kxed-primary'))
    const invalid = page.locator('#region_invalid')
    assert.equal(await invalid.getAttribute('aria-invalid'), 'true')
    const cityShell = page.locator('[data-livecell-field="city"] .kxed-input-wrap')
    assert.equal(await computed(invalid, 'border-top-color'), await computed(cityShell, 'border-top-color'))
    assert.equal(await computed(invalid, 'border-top-color'), await tokenColor(page, '--kxed-danger'))
  })
})

test('a tree select expands a node on the server and shows the chosen leaf in its trigger', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="region_md"]')
    await page.locator('#region_md').click()
    await field.locator('[role="treeitem"]', { hasText: 'Asia' }).locator('.kxed-tree-toggle').click()
    const china = field.locator('.kxed-tree-label', { hasText: 'China' })
    await china.waitFor({ state: 'visible' })
    await china.click()
    await page.waitForFunction(() => document.getElementById('region_md').textContent.includes('China'))
  })
})

test('multiple tree select values share the tag pill: tier height and font, a focusable remove key and Backspace on the trigger', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    for (const [name, height, size] of [
      ['picked_sm', 18, '12px'],
      ['picked_md', 22, '12px'],
      ['picked_lg', 26, '14px'],
    ]) {
      const tag = page.locator(`#${name}-tags > .kxed-tag`).first()
      assert.equal(await tag.evaluate((element) => element.getBoundingClientRect().height), height, `${name} tag height`)
      assert.equal(await computed(tag, 'font-size'), size, `${name} tag font size`)
      assert.equal(await computed(tag, 'font-weight'), '600')
    }
    const tags = page.locator('#picked_md-tags > .kxed-tag')
    const remove = page.locator('#picked_md-tags').getByRole('button', { name: 'Remove China', exact: true })
    await remove.focus()
    assert.equal(await remove.evaluate((element) => element === document.activeElement && element.tabIndex === 0), true, 'the remove key takes keyboard focus')
    await page.keyboard.press('Enter')
    await tags.filter({ hasText: 'China' }).waitFor({ state: 'detached' })
    assert.equal(await tags.count(), 1)
    await page.waitForFunction(() => document.activeElement?.id === 'picked_md')
    await page.locator('#picked_md').focus()
    await page.keyboard.press('Backspace')
    await tags.filter({ hasText: 'Germany' }).waitFor({ state: 'detached' })
    assert.equal(await tags.count(), 0)
  })
})

test('a single chip and a chip group share the tier font size, helper text sits outside the pill and lg options grow', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const pill = page.locator('[data-livecell-field="agree"] > label.kxed-label')
    const option = page.locator('[data-livecell-field="colors"] label.kxed-chip-field').first()
    assert.equal(await computed(pill, 'font-size'), '12px')
    assert.equal(await computed(pill, 'font-size'), await computed(option, 'font-size'))
    const pillBox = await pill.boundingBox()
    const helperBox = await page.locator('#agree-helper').boundingBox()
    assert.ok(helperBox.y >= pillBox.y + pillBox.height, 'helper text starts below the pill')
    const invalidPill = await page.locator('[data-livecell-field="consent"] > label.kxed-label').boundingBox()
    const errorBox = await page.locator('#consent-error').boundingBox()
    assert.ok(errorBox.y >= invalidPill.y + invalidPill.height, 'the error starts below the pill')
    const channel = page.locator('[data-livecell-field="channels"] .kxed-checkbox-list label').first()
    assert.equal(await computed(channel, 'font-size'), '16px')
  })
})

for (const [kind, name] of [
  ['repeater', 'contacts'],
  ['builder', 'sections'],
]) {
  test(`collapsing and expanding a ${kind} item runs a height transition on the item body`, async () => {
    const opened = await open(browser, PATH, LIGHT)
    await within(opened, async (page) => {
      const field = page.locator(`[data-livecell-field="${name}"]`)
      const body = field.locator(`.kxed-${kind}-body`).first()
      const transitioning = () => page.waitForFunction((bodyClass) => document.getAnimations().some((animation) => animation instanceof CSSTransition && animation.effect?.target?.classList.contains(bodyClass)), `kxed-${kind}-body`)
      await field.locator(`.kxed-${kind}-toggle`).first().click()
      await transitioning()
      await body.waitFor({ state: 'hidden' })
      await field.locator(`.kxed-${kind}-toggle`).first().click()
      await transitioning()
      await body.waitFor({ state: 'visible' })
    })
  })
}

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

// 禁用的 Repeater 与带已有文件的 FileUpload、只读的 KeyValue 与 Builder 不给可点的集合按钮，子控件随外层锁定；lg 档的行内按钮与密码显示键随字段放大。
test('locked collections offer no collection buttons and large fields grow their inline buttons', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const field = (name) => page.locator(`[data-livecell-field="${name}"]`)
    for (const name of ['shipped_lines', 'frozen_meta', 'frozen_sections', 'locked_files']) {
      assert.equal(await field(name).locator('button[data-livecell-click]').count(), 0, `${name} has no collection buttons`)
    }
    assert.equal(
      await field('frozen_sections')
        .locator('input[name$=".headline"]')
        .evaluate((input) => input.readOnly || input.disabled),
      true,
      'builder children follow the readonly builder',
    )
    assert.equal(
      await field('locked_files')
        .locator('input[type="file"]')
        .evaluate((input) => input.disabled),
      true,
      'the disabled upload has no usable file picker',
    )
    const file = field('locked_files').locator('.kxed-file-item')
    assert.equal(await file.count(), 1, 'the locked upload lists its existing file')
    assert.equal(await file.locator('button').count(), 0, 'the existing file has no delete, reorder or upload button')
    assert.equal(await file.locator('a[download="contract.pdf"]').count(), 1, 'the existing file keeps its download link')
    const emails = field('shipped_lines').locator('input[name$=".email"]')
    assert.equal(await emails.count(), 2)
    assert.equal(await emails.evaluateAll((inputs) => inputs.every((input) => input.disabled)), true, 'repeater children follow the disabled repeater')
    assert.equal(
      await field('frozen_meta')
        .locator('input[value="prod"]')
        .evaluate((input) => input.readOnly),
      true,
    )

    const large = await page.evaluate(() => {
      const size = (selector) => {
        const element = document.querySelector(selector)
        return { height: Math.round(element.getBoundingClientRect().height), font: getComputedStyle(element).fontSize }
      }
      return { action: size('[data-livecell-field="contacts_lg"] .kxed-repeater-actions button'), reveal: size('[data-livecell-field="secret_lg"] .kxed-affix .kxed-button'), input: size('[data-livecell-field="secret_lg"] .kxed-input') }
    })
    assert.equal(large.action.font, large.input.font, 'repeater buttons take the large font size')
    assert.equal(large.reveal.font, large.input.font, 'the reveal key takes the large font size')
    assert.ok(large.action.height > 28 && large.reveal.height > 28, `inline buttons grow with the lg field: ${JSON.stringify(large)}`)
  })
})

// 只读的 TextInput、MarkdownEditor 与 RichText 同取 --kxed-readonly 底，禁用的三者同取 --kxed-disabled 底；编辑器的工具栏按钮两种都不可点。
test('readonly and disabled text, markdown and rich text fields share one locked look per state', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const background = (name, shell) => computed(page.locator(`[data-livecell-field="${name}"] ${shell}`), 'background-color')
    const readonly = await tokenColor(page, '--kxed-readonly')
    const disabled = await tokenColor(page, '--kxed-disabled')
    assert.notEqual(readonly, await tokenColor(page, '--kxed-surface'), 'readonly differs from an editable shell')
    for (const [name, shell, expected] of [
      ['frozen_code', '.kxed-input-wrap', readonly],
      ['frozen_notes', '.kxed-markdown-wrap', readonly],
      ['frozen_body', '.kxed-rich-text-editor', readonly],
      ['archived_code', '.kxed-input-wrap', disabled],
      ['archived_notes', '.kxed-markdown-wrap', disabled],
      ['archived_body', '.kxed-rich-text-editor', disabled],
    ]) {
      assert.equal(await background(name, shell), expected, `${name} shell background`)
    }
    // 链接、撤销与重做也要锁住：Trix 会按动作可用性改写带 data-trix-action 的键。
    for (const name of ['frozen_notes', 'archived_notes', 'frozen_body', 'archived_body']) {
      const buttons = page.locator(`[data-livecell-field="${name}"] :is(.kxed-markdown-toolbar button, .kxed-rich-text-toolbar .kxed-rich-text-button)`)
      assert.ok((await buttons.count()) > 0, `${name} renders its toolbar`)
      assert.equal(await buttons.evaluateAll((all) => all.every((button) => button.disabled && getComputedStyle(button).cursor === 'not-allowed')), true, `${name} toolbar buttons are locked`)
    }
    assert.equal(await page.locator('#frozen_code').evaluate((input) => input.readOnly && !input.disabled), true)
  })
})

// 复制路径键在没有悬停的触屏上同样可见：不透明、平时取 muted 文字，聚焦后换主色文字。
test('json view copy keys stay visible without hover and turn primary on focus', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const copy = page.locator('.kxed-json-copy').first()
    assert.equal(await computed(copy, 'opacity'), '1')
    assert.equal(await computed(copy, 'color'), await tokenColor(page, '--kxed-muted'))
    await copy.focus()
    await copy.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
    assert.equal(await computed(copy, 'color'), await tokenColor(page, '--kxed-primary-text'))
  })
})
