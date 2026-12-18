import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, computed, horizontalOverflow, launch, open, tokenColor, within } from './support.mjs'

// /components 上的 Rating、PinInput、TreeSelect（含多选已选项）、Chip、JsonView、非就绪 widget 与独立 Pagination：三种模式下无失败信号、无横向溢出、无 axe 违规，再按可访问名、计算样式与过渡核对每个控件与每块卡片；锁定字段见 locked-fields.test.mjs。
const [LIGHT, , MOBILE] = MODES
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

// 半星把每颗星拆成等宽相邻的两半，前半的结束边贴着后半的起始边；窄屏上全部留在视口内，只有清除键撑到触屏点击区。
test('a narrow half-star field keeps every half reachable in ascending visual order', async () => {
  await within(await open(browser, PATH, MOBILE), async (page) => {
    const stars = page.locator('[data-livecell-field="half"] .kxed-rating label')
    const boxes = await stars.evaluateAll((labels) =>
      labels.map((label) => {
        const { left, right, top, width, height } = label.getBoundingClientRect()
        return { id: label.htmlFor, left, right, top, width, height }
      }),
    )
    const summary = JSON.stringify(boxes)
    assert.ok(
      boxes.every((b) => b.left >= 0 && b.right <= MOBILE.viewport.width && (b.id === 'half-clear' ? b.width >= 44 && b.height >= 44 : b.width > 0)),
      summary,
    )
    const byId = Object.fromEntries(boxes.map((b) => [b.id, b]))
    for (let star = 1; star <= 5; star += 1) {
      const start = byId[`half-${star - 0.5}`]
      const end = byId[`half-${star}`]
      assert.ok(Math.abs(start.right - end.left) < 0.5 && start.top === end.top && Math.abs(start.width - end.width) < 0.5, `star ${star}: ${summary}`)
    }
    const visual = boxes.sort((a, b) => a.top - b.top || a.left - b.left).map((b) => b.id)
    assert.deepEqual(visual, ['half-clear', ...Array.from({ length: 10 }, (_, i) => `half-${(i + 1) / 2}`)])
    await page.locator('label[for="half-4.5"]').click()
    await untilState(page, (state) => state.half === '4.5')
    assert.equal(await page.getByRole('radio', { name: '4.5 / 5', exact: true }).isChecked(), true)
  })
})

// 悬停预览只靠 CSS：指针所在的星与分值更低的星取填充色，分值更高的星退回空色，与已选分值无关。
test('hovering the third star lights it and the stars before it', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const star = (score) => page.locator(`label[for="score-${score}"]`)
    await star(3).hover()
    await page.locator('[data-livecell-field="score"] .kxed-rating').evaluate((rating) => Promise.allSettled(rating.getAnimations({ subtree: true }).map((animation) => animation.finished)))
    const colors = []
    for (const score of [1, 2, 3, 4, 5]) colors.push(await computed(star(score), 'color'))
    const summary = JSON.stringify(colors)
    assert.equal(new Set(colors.slice(0, 3)).size, 1, summary)
    assert.equal(new Set(colors.slice(3)).size, 1, summary)
    assert.notEqual(colors[0], colors[3], summary)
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

// 收起时服务端不再渲染子层：扩展把它放回原处，inert 地反向播放 kxed-slide 并收拢高度，播完才离开 DOM；减少动态效果时直接移除。
test('collapsing a tree node plays the child group out before it leaves the DOM', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="region_md"]')
    const toggle = field.locator('[role="treeitem"]', { hasText: 'Asia' }).first().locator('.kxed-tree-toggle').first()
    const group = field.locator('.kxed-tree-group')
    const leaving = () =>
      page.evaluate(
        () =>
          new Promise((resolve) => {
            const observer = new MutationObserver(() => {
              const node = document.querySelector('[data-livecell-field="region_md"] .kxed-tree-group[data-state="leaving"]')
              if (!node) return
              observer.disconnect()
              resolve({ inert: node.inert, animation: getComputedStyle(node).animationName })
            })
            observer.observe(document.body, { subtree: true, childList: true, attributes: true })
          }),
      )
    await page.locator('#region_md').click()
    await toggle.click()
    await group.first().waitFor({ state: 'visible' })
    const seen = leaving()
    await toggle.click()
    assert.deepEqual(await seen, { inert: true, animation: 'kxed-slide' })
    await group.first().waitFor({ state: 'detached' })

    await page.emulateMedia({ reducedMotion: 'reduce' })
    await toggle.click()
    await group.first().waitFor({ state: 'visible' })
    await page.evaluate(() => {
      window.__kxedTreeLeaving = false
      new MutationObserver(() => {
        if (document.querySelector('.kxed-tree-group[data-state="leaving"]')) window.__kxedTreeLeaving = true
      }).observe(document.body, { subtree: true, childList: true, attributes: true })
    })
    await toggle.click()
    await group.first().waitFor({ state: 'detached' })
    assert.equal(await page.evaluate(() => window.__kxedTreeLeaving), false, 'reduced motion removes the group at once')
  })
})

test('multiple tree select values share the tag pill: tier height and font, a remove key out of the tab order and Backspace on the trigger', async () => {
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
    // 照 Mantine Pill：移除键不进 Tab 序、对读屏隐藏，键盘经触发器上的 Backspace 移除。
    const remove = tags.filter({ hasText: 'China' }).locator('.kxed-tag-close')
    assert.deepEqual(await remove.evaluate((element) => [element.tabIndex, element.getAttribute('aria-hidden')]), [-1, 'true'], 'the remove key stays out of the tab order')
    await remove.click()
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
    const optionBox = await option.boundingBox()
    assert.deepEqual(
      [pillBox, optionBox, invalidPill].map((box) => Math.round(box.height)),
      [30, 30, 36],
      'chips sit on the 30/36/42 control height ladder',
    )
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
      const toggle = field.locator('button[aria-expanded]').first()
      await toggle.click()
      await transitioning()
      await body.waitFor({ state: 'hidden' })
      await toggle.click()
      await transitioning()
      await body.waitFor({ state: 'visible' })
    })
  })
}

// 独立 Pagination 在桌面 1440 宽与手机 375 宽下：总数文案与列表同步翻页，导航不横向溢出、文案与页码不重叠。
for (const viewport of [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]) {
  test(`a standalone pagination at ${viewport.width}px states the total and pages through the invoices`, async () => {
    await within(await open(browser, PATH, { ...LIGHT, viewport }), async (page) => {
      const nav = page.locator('nav.kxed-pagination', { has: page.locator('.kxed-pagination-total') })
      const total = nav.locator('.kxed-pagination-total')
      assert.equal(await total.textContent(), '1-10 of 95')
      assert.equal(await page.locator('#invoice-list li').first().textContent(), 'Invoice 001')
      await nav.getByRole('button', { name: 'Page 2', exact: true }).click()
      await page.waitForFunction(() => document.querySelector('.kxed-pagination-total')?.textContent === '11-20 of 95')
      assert.equal(await page.locator('#invoice-list li').first().textContent(), 'Invoice 011')
      assert.equal(await nav.getByRole('button', { name: 'Page 2', exact: true }).getAttribute('aria-current'), 'page')
      const boxes = await nav.evaluate((element) => ({ nav: element.getBoundingClientRect().right, total: element.querySelector('.kxed-pagination-total').getBoundingClientRect(), list: element.querySelector('.kxed-pagination-list').getBoundingClientRect() }))
      const summary = JSON.stringify(boxes)
      assert.ok(boxes.list.right <= viewport.width && boxes.nav <= viewport.width, summary)
      assert.ok(boxes.total.bottom <= boxes.list.top || boxes.total.right <= boxes.list.left, summary)
      assert.ok((await horizontalOverflow(page)) <= 0)
    })
  })
}

// 页面在 Asia/Shanghai 打开：过期卡片标题行的 10:42 UTC 由 runtime 改写成查看者时区的 18:42。
test('each widget card states its own reading without hiding its heading', async () => {
  const opened = await open(browser, PATH, { ...LIGHT, timezoneId: 'Asia/Shanghai' })
  await within(opened, async (page) => {
    const card = (heading) => page.locator('section.kxed-widget', { has: page.getByRole('heading', { name: heading, exact: true }) })
    const loading = card('Pending payouts')
    assert.equal(await loading.getAttribute('data-state'), 'loading')
    assert.equal(await loading.getAttribute('aria-busy'), 'true')
    assert.equal(await loading.getByRole('status').textContent(), 'TotalLoading', 'the stat keeps its label and the skeleton value reads Loading')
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
    assert.equal(await stale.locator('.kxed-widget-updated').textContent(), 'May be out of date; updated 2026-10-19 18:42')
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

// 复制路径键在没有悬停的触屏上同样可见：不透明，是 ActionIcon xs。
test('json view copy keys stay visible without hover', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const copy = page.locator('.kxed-json-copy [data-kxed-copy-button]').first()
    assert.equal(await computed(copy, 'opacity'), '1')
    assert.equal(await copy.isVisible(), true)
  })
})

// Image 固定尺寸框锁定轨道并按比例在窄容器内收缩：极高/极宽/正方图与 Cover 不撑破框，失败时隐藏 img 露出自定义 fallback。
test('image contain and cover stay inside the sized frame and shrink proportionally in narrow containers', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    await page.locator('#image-fit-samples').scrollIntoViewIfNeeded()
    await page.waitForFunction(() => {
      const broken = document.querySelector('[data-image-sample="fallback-alert"] img')
      const loaded = [...document.querySelectorAll('#image-fit-samples img')].filter((img) => img !== broken)
      return broken && broken.style.display === 'none' && loaded.every((img) => img.complete && img.naturalWidth > 0)
    })
    const measure = (name) =>
      page.locator(`[data-image-sample="${name}"]`).evaluate((root) => {
        const frame = root.querySelector('.kxed-image')
        const img = root.querySelector('.kxed-image-img')
        const fallback = root.querySelector('.kxed-image-fallback')
        const alert = fallback?.querySelector('.kxed-alert')
        const rect = (el) => {
          const box = el.getBoundingClientRect()
          return { width: Number(box.width.toFixed(2)), height: Number(box.height.toFixed(2)) }
        }
        return {
          frame: rect(frame),
          img: rect(img),
          imgDisplay: getComputedStyle(img).display,
          objectFit: getComputedStyle(img).objectFit,
          natural: { width: img.naturalWidth, height: img.naturalHeight },
          fallback: rect(fallback),
          alert: alert ? rect(alert) : null,
        }
      })
    const close = (actual, expected, label) => {
      assert.ok(Math.abs(actual - expected) <= 1, `${label}: expected ${expected}, got ${actual}`)
    }

    for (const [name, fit] of [
      ['contain-tall-png', 'contain'],
      ['contain-tall-svg', 'contain'],
      ['contain-wide', 'contain'],
      ['contain-square', 'contain'],
      ['cover-tall', 'cover'],
    ]) {
      const m = await measure(name)
      assert.equal(m.objectFit, fit, name)
      close(m.frame.width, 224, `${name} frame.width`)
      close(m.frame.height, 168, `${name} frame.height`)
      close(m.img.width, 224, `${name} img.width`)
      close(m.img.height, 168, `${name} img.height`)
    }

    for (const name of ['narrow-contain-tall', 'narrow-contain-wide']) {
      const m = await measure(name)
      assert.equal(m.objectFit, 'contain', name)
      close(m.frame.width, 160, `${name} frame.width`)
      close(m.frame.height, 120, `${name} frame.height`)
      close(m.img.width, 160, `${name} img.width`)
      close(m.img.height, 120, `${name} img.height`)
    }

    const broken = await measure('fallback-alert')
    assert.equal(broken.imgDisplay, 'none')
    close(broken.frame.width, 224, 'fallback-alert frame.width')
    close(broken.frame.height, 168, 'fallback-alert frame.height')
    assert.ok(broken.alert && broken.alert.width > 100 && broken.alert.width <= 224, JSON.stringify(broken))
  })
})
