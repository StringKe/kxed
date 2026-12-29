import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, axe, computed, horizontalOverflow, launch, open, tokenColor, within } from './support'

interface ComponentState {
  score?: string
  half?: string
}

type ProbeWindow = typeof window & { __kxedTreeLeaving: boolean }

// /components 上的 Rating、PinInput、TreeSelect（含多选已选项）、Chip、JsonView、非就绪 widget 与独立 Pagination：三种模式下无失败信号、无横向溢出、无 axe 违规，再按可访问名、计算样式与过渡核对每个控件与每块卡片；锁定字段见 locked-fields.test.ts。
const [LIGHT, , MOBILE] = MODES
const PATH = '/components'
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const mode of MODES) {
  it.concurrent(`${PATH} 在 ${mode.name} 模式下连接后没有报错、横向溢出与 axe 违规`, async () => {
    const opened = await open(browser, PATH, mode)
    try {
      expect(await opened.failures()).toStrictEqual([])
      expect((await horizontalOverflow(opened.page)) <= 0, `${PATH} 在 ${mode.viewport.width}px 宽下横向滚动`).toBeTruthy()
      expect(await axe(opened.page)).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}

function serverState(page: Page) {
  return page.evaluate((): ComponentState => JSON.parse(window.element('#component-state').textContent))
}

// 在测试进程里轮询服务端状态：字符串形式的 waitForFunction 要在页面里 eval，会被 script-src 'self' 拦下。
async function untilState(page: Page, check: (state: ComponentState) => boolean, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const state = await serverState(page)
    if (check(state)) return state
    if (Date.now() > deadline) throw new Error(`#component-state never matched: ${JSON.stringify(state)}`)
    await page.waitForTimeout(50)
  }
}

it('评分星是带名称的单选项，点击选中分值，只读评分是一张图片', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    // 名称默认按子串匹配，「5 / 5」会命中「1.5 / 5」，这里一律精确匹配。
    const radio = (name: string) => page.getByRole('radio', { name, exact: true })
    for (const score of [1, 2, 3, 4, 5]) {
      expect(await radio(`${score} / 5`).count(), `两个可编辑评分里都有 ${score} 分`).toBe(2)
    }
    expect(await radio('2.5 / 5').isChecked()).toBe(true)
    expect(await radio('Clear rating').count()).toBe(1)
    expect(await page.getByRole('img', { name: '4 / 5', exact: true }).count()).toBe(1)
    await page.locator('label[for="score-3"]').click()
    expect(await page.locator('#score-3').isChecked()).toBe(true)
    await untilState(page, (state) => state.score === '3')
  })
})

// 半星把每颗星拆成等宽相邻的两半，前半的结束边贴着后半的起始边；窄屏上全部留在视口内，只有清除键撑到触屏点击区。
it('窄屏上的半星字段每一半都点得到，视觉顺序从低到高', async () => {
  await within(await open(browser, PATH, MOBILE), async (page) => {
    const stars = page.locator('[data-livecell-field="half"] .kxed-rating label')
    const boxes = await stars.evaluateAll((labels: HTMLLabelElement[]) =>
      labels.map((label) => {
        const { left, right, top, width, height } = label.getBoundingClientRect()
        return { id: label.htmlFor, left, right, top, width, height }
      }),
    )
    const summary = JSON.stringify(boxes)
    expect(
      boxes.every((b) => b.left >= 0 && b.right <= MOBILE.viewport.width && (b.id === 'half-clear' ? b.width >= 44 && b.height >= 44 : b.width > 0)),
      summary,
    ).toBeTruthy()
    const byId = Object.fromEntries(boxes.map((b) => [b.id, b]))
    for (let star = 1; star <= 5; star += 1) {
      const start = defined(byId[`half-${star - 0.5}`], `第 ${star} 颗星前半`)
      const end = defined(byId[`half-${star}`], `第 ${star} 颗星后半`)
      expect(Math.abs(start.right - end.left) < 0.5 && start.top === end.top && Math.abs(start.width - end.width) < 0.5, `第 ${star} 颗星: ${summary}`).toBeTruthy()
    }
    const visual = boxes.sort((a, b) => a.top - b.top || a.left - b.left).map((b) => b.id)
    expect(visual).toStrictEqual(['half-clear', ...Array.from({ length: 10 }, (_, i) => `half-${(i + 1) / 2}`)])
    await page.locator('label[for="half-4.5"]').click()
    await untilState(page, (state) => state.half === '4.5')
    expect(await page.getByRole('radio', { name: '4.5 / 5', exact: true }).isChecked()).toBe(true)
  })
})

// 悬停预览只靠 CSS：指针所在的星与分值更低的星取填充色，分值更高的星退回空色，与已选分值无关。
it('悬停第三颗星时点亮它和它之前的星', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const star = (score: number) => page.locator(`label[for="score-${score}"]`)
    await star(3).hover()
    await page.locator('[data-livecell-field="score"] .kxed-rating').evaluate((rating) => Promise.allSettled(rating.getAnimations({ subtree: true }).map((animation) => animation.finished)))
    const colors: string[] = []
    for (const score of [1, 2, 3, 4, 5]) colors.push(await computed(star(score), 'color'))
    const summary = JSON.stringify(colors)
    expect(new Set(colors.slice(0, 3)).size, summary).toBe(1)
    expect(new Set(colors.slice(3)).size, summary).toBe(1)
    expect(colors[0], summary).not.toBe(colors[3])
  })
})

it('PinInput 的格子放在带标签的分组里，按位置和总长命名', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const code = page.getByRole('group', { name: 'Verification code', exact: true })
    expect(await code.getByRole('textbox').count()).toBe(6)
    for (let index = 1; index <= 6; index += 1) {
      expect(await code.getByRole('textbox', { name: `Character ${index} of 6`, exact: true }).count()).toBe(1)
    }
    const voucher = page.getByRole('group', { name: 'Voucher', exact: true })
    expect(await voucher.getByRole('textbox', { name: 'Character 4 of 4', exact: true }).count()).toBe(1)
  })
})

it('TreeSelect 触发键与输入框同壳：各档高度、1px 边框、聚焦取主色、无效时取危险色', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    for (const [name, height] of [
      ['region_sm', 30],
      ['region_md', 36],
      ['region_lg', 42],
    ]) {
      const trigger = page.locator(`#${name}`)
      expect(await trigger.evaluate((element) => element.getBoundingClientRect().height), `${name} 高度`).toBe(height)
      expect(await computed(trigger, 'border-top-width')).toBe('1px')
      expect(await computed(trigger, 'border-top-style')).toBe('solid')
    }
    const trigger = page.locator('#region_md')
    await trigger.focus()
    // 边框色带过渡，聚焦后立刻读到的是过渡起点。
    await trigger.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
    expect(await computed(trigger, 'border-top-color')).toBe(await tokenColor(page, '--kxed-primary'))
    const invalid = page.locator('#region_invalid')
    expect(await invalid.getAttribute('aria-invalid')).toBe('true')
    const cityShell = page.locator('[data-livecell-field="city"] .kxed-input-wrap')
    expect(await computed(invalid, 'border-top-color')).toBe(await computed(cityShell, 'border-top-color'))
    expect(await computed(invalid, 'border-top-color')).toBe(await tokenColor(page, '--kxed-danger'))
  })
})

it('TreeSelect 经服务端展开节点，触发键显示选中的叶子', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const field = page.locator('[data-livecell-field="region_md"]')
    await page.locator('#region_md').click()
    await field.locator('[role="treeitem"]', { hasText: 'Asia' }).locator('.kxed-tree-toggle').click()
    const china = field.locator('.kxed-tree-label', { hasText: 'China' })
    await china.waitFor({ state: 'visible' })
    await china.click()
    await expect(page.waitForFunction(() => window.element('#region_md').textContent.includes('China'))).resolves.not.toThrow()
  })
})

// 收起时服务端不再渲染子层：扩展把它放回原处，inert 地反向播放 kxed-slide 并收拢高度，播完才离开 DOM；减少动态效果时直接移除。
it('收起树节点时子层先播完离场动画再离开 DOM', async () => {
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
              const node = document.querySelector<HTMLElement>('[data-livecell-field="region_md"] .kxed-tree-group[data-state="leaving"]')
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
    expect(await seen).toStrictEqual({ inert: true, animation: 'kxed-slide, kxed-collapse' })
    await group.first().waitFor({ state: 'detached' })

    await page.emulateMedia({ reducedMotion: 'reduce' })
    await toggle.click()
    await group.first().waitFor({ state: 'visible' })
    await page.evaluate(() => {
      ;(window as ProbeWindow).__kxedTreeLeaving = false
      new MutationObserver(() => {
        if (document.querySelector('.kxed-tree-group[data-state="leaving"]')) (window as ProbeWindow).__kxedTreeLeaving = true
      }).observe(document.body, { subtree: true, childList: true, attributes: true })
    })
    await toggle.click()
    await group.first().waitFor({ state: 'detached' })
    expect(await page.evaluate(() => (window as ProbeWindow).__kxedTreeLeaving), '减少动态效果时子层立即移除').toBe(false)
  })
})

it('多选 TreeSelect 的已选项用标签胶囊：各档高度与字号，移除键不进 Tab 序，触发键上按 Backspace 移除', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    for (const [name, height, size] of [
      ['picked_sm', 18, '10px'],
      ['picked_md', 22, '12px'],
      ['picked_lg', 25, '14px'],
    ]) {
      const tag = page.locator(`#${name}-tags > .kxed-tag`).first()
      expect(await tag.evaluate((element) => element.getBoundingClientRect().height), `${name} 标签高度`).toBe(height)
      expect(await computed(tag, 'font-size'), `${name} 标签字号`).toBe(size)
      expect(await computed(tag, 'font-weight')).toBe('400')
    }
    const tags = page.locator('#picked_md-tags > .kxed-tag')
    // 照 Mantine Pill：移除键不进 Tab 序、对读屏隐藏，键盘经触发器上的 Backspace 移除。
    const remove = tags.filter({ hasText: 'China' }).locator('.kxed-tag-close')
    expect(await remove.evaluate((element: HTMLElement) => [element.tabIndex, element.getAttribute('aria-hidden')]), '移除键不进 Tab 序').toStrictEqual([-1, 'true'])
    await remove.click()
    await tags.filter({ hasText: 'China' }).waitFor({ state: 'detached' })
    expect(await tags.count()).toBe(1)
    await page.waitForFunction(() => document.activeElement?.id === 'picked_md')
    await page.locator('#picked_md').focus()
    await page.keyboard.press('Backspace')
    await tags.filter({ hasText: 'Germany' }).waitFor({ state: 'detached' })
    expect(await tags.count()).toBe(0)
  })
})

it('单个 Chip 与 Chip 组同档字号一致，辅助文字在胶囊外，lg 选项放大', async () => {
  const opened = await open(browser, PATH, LIGHT)
  await within(opened, async (page) => {
    const pill = page.locator('[data-livecell-field="agree"] > label.kxed-label')
    const option = page.locator('[data-livecell-field="colors"] label.kxed-chip-field').first()
    expect(await computed(pill, 'font-size')).toBe('12px')
    expect(await computed(pill, 'font-size')).toBe(await computed(option, 'font-size'))
    const pillBox = defined(await pill.boundingBox(), '胶囊')
    const helperBox = defined(await page.locator('#agree-helper').boundingBox(), '辅助文字')
    expect(helperBox.y >= pillBox.y + pillBox.height, '辅助文字从胶囊下方开始').toBeTruthy()
    const invalidPill = defined(await page.locator('[data-livecell-field="consent"] > label.kxed-label').boundingBox(), '无效胶囊')
    const errorBox = defined(await page.locator('#consent-error').boundingBox(), '错误文字')
    expect(errorBox.y >= invalidPill.y + invalidPill.height, '错误文字从胶囊下方开始').toBeTruthy()
    const optionBox = defined(await option.boundingBox(), '选项胶囊')
    expect(
      [pillBox, optionBox, invalidPill].map((box) => Math.round(box.height)),
      'Chip 走自己的 23/28/32 高度阶梯',
    ).toStrictEqual([23, 23, 28])
    const channel = page.locator('[data-livecell-field="channels"] .kxed-checkbox-list label').first()
    expect(await computed(channel, 'font-size')).toBe('16px')
  })
})

for (const [kind, name] of [
  ['repeater', 'contacts'],
  ['builder', 'sections'],
]) {
  it(`收起与展开 ${kind} 条目时条目主体跑高度过渡`, async () => {
    const opened = await open(browser, PATH, LIGHT)
    await within(opened, async (page) => {
      const field = page.locator(`[data-livecell-field="${name}"]`)
      const body = field.locator(`.kxed-${kind}-body`).first()
      const transitioning = () => page.waitForFunction((bodyClass) => document.getAnimations().some((animation) => animation instanceof CSSTransition && (animation.effect as KeyframeEffect | null)?.target?.classList.contains(bodyClass)), `kxed-${kind}-body`)
      const toggle = field.locator('button[aria-expanded]').first()
      await toggle.click()
      await transitioning()
      await body.waitFor({ state: 'hidden' })
      await toggle.click()
      await transitioning()
      await expect(body.waitFor({ state: 'visible' })).resolves.not.toThrow()
    })
  })
}

// 独立 Pagination 在桌面 1440 宽与手机 375 宽下：总数文案与列表同步翻页，导航不横向溢出、文案与页码不重叠。
for (const viewport of [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]) {
  it(`${viewport.width}px 宽下独立分页显示总数，翻页后发票列表同步`, async () => {
    await within(await open(browser, PATH, { ...LIGHT, viewport }), async (page) => {
      const nav = page.locator('nav.kxed-pagination', { has: page.locator('.kxed-pagination-total') })
      const total = nav.locator('.kxed-pagination-total')
      expect(await total.textContent()).toBe('1-10 of 95')
      expect(await page.locator('#invoice-list li').first().textContent()).toBe('Invoice 001')
      await nav.getByRole('button', { name: 'Page 2', exact: true }).click()
      await page.waitForFunction(() => document.querySelector('.kxed-pagination-total')?.textContent === '11-20 of 95')
      expect(await page.locator('#invoice-list li').first().textContent()).toBe('Invoice 011')
      expect(await nav.getByRole('button', { name: 'Page 2', exact: true }).getAttribute('aria-current')).toBe('page')
      const boxes = await nav.evaluate((element) => ({ nav: element.getBoundingClientRect().right, total: window.element('.kxed-pagination-total', element).getBoundingClientRect(), list: window.element('.kxed-pagination-list', element).getBoundingClientRect() }))
      const summary = JSON.stringify(boxes)
      expect(boxes.list.right <= viewport.width && boxes.nav <= viewport.width, summary).toBeTruthy()
      expect(boxes.total.bottom <= boxes.list.top || boxes.total.right <= boxes.list.left, summary).toBeTruthy()
      expect((await horizontalOverflow(page)) <= 0).toBeTruthy()
    })
  })
}

// 页面在 Asia/Shanghai 打开：过期卡片标题行的 10:42 UTC 由 runtime 改写成查看者时区的 18:42。
it('每张 widget 卡片给出自己的读数状态，标题保持可见', async () => {
  const opened = await open(browser, PATH, { ...LIGHT, timezoneId: 'Asia/Shanghai' })
  await within(opened, async (page) => {
    const card = (heading: string) => page.locator('section.kxed-widget', { has: page.getByRole('heading', { name: heading, exact: true }) })
    const loading = card('Pending payouts')
    expect(await loading.getAttribute('data-state')).toBe('loading')
    expect(await loading.getAttribute('aria-busy')).toBe('true')
    expect(await loading.getByRole('status').textContent(), '统计项保留标签，占位值读作 Loading').toBe('TotalLoading')
    expect(await card('Refunds').getAttribute('data-state')).toBe('empty')
    expect(await card('Refunds').locator('.kxed-widget-status').textContent()).toBe('No data')
    expect(await card('Settlements').getByRole('alert').textContent()).toBe('Settlements are unavailable')
    expect(await card('Payroll').getAttribute('data-state')).toBe('forbidden')
    expect(await card('Archived orders').getAttribute('data-state')).toBe('not-found')
    const stale = card('Daily revenue')
    expect(await stale.getAttribute('data-kxed-stale')).toBe('true')
    expect(await stale.locator('.kxed-stat-value').textContent()).toBe('$1,380.00')
    const updated = stale.locator('.kxed-widget-updated time')
    expect(await updated.getAttribute('datetime')).toBe('2026-10-19T10:42Z')
    expect(await stale.locator('.kxed-widget-updated').textContent()).toBe('May be out of date; updated 2026-10-19 18:42')
  })
})

// /users 的 Joined 列是 `DateColumn::viewer_time_zone` 加 `date_only`：UTC 20:30 在两个时区落在不同的日期，翻页 morph 之后照样改写。
it('按查看者时区的日期列显示浏览器时区下的日历日期', async () => {
  const joined = (page: Page, instant: string) => page.locator(`.kxed-table time[datetime="${instant}"]`)
  await within(await open(browser, '/users', { ...LIGHT, timezoneId: 'Asia/Shanghai' }), async (page) => {
    expect(await joined(page, '2026-09-01T20:30:00Z').textContent()).toBe('2026-09-02')
    await page.locator('a[rel="next"]').first().click()
    await page.waitForFunction(() => document.querySelector('.kxed-table time[datetime="2026-09-06T20:30:00Z"]')?.textContent === '2026-09-07')
  })
  await within(await open(browser, '/users', { ...LIGHT, timezoneId: 'UTC' }), async (page) => {
    expect(await joined(page, '2026-09-01T20:30:00Z').textContent()).toBe('2026-09-01')
  })
})

// 复制路径键在没有悬停的触屏上同样可见：不透明，是 ActionIcon xs。
it('JsonView 的复制键不悬停也可见', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const copy = page.locator('.kxed-json-copy [data-kxed-copy-button]').first()
    expect(await computed(copy, 'opacity')).toBe('1')
    expect(await copy.isVisible()).toBe(true)
  })
})

// Image 固定尺寸框锁定轨道并按比例在窄容器内收缩：极高/极宽/正方图与 Cover 不撑破框，失败时隐藏 img 露出自定义 fallback。
it('图片的 contain 与 cover 不超出固定尺寸框，窄容器内按比例收缩', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    await page.locator('#image-fit-samples').scrollIntoViewIfNeeded()
    await page.waitForFunction(() => {
      const broken = document.querySelector<HTMLImageElement>('[data-image-sample="fallback-alert"] img')
      const loaded = [...document.querySelectorAll<HTMLImageElement>('#image-fit-samples img')].filter((img) => img !== broken)
      return broken?.style.display === 'none' && loaded.every((img) => img.complete && img.naturalWidth > 0)
    })
    const measure = (name: string) =>
      page.locator(`[data-image-sample="${name}"]`).evaluate((root) => {
        const frame = window.element('.kxed-image', root)
        const img = window.element<HTMLImageElement>('.kxed-image-img', root)
        const fallback = window.element('.kxed-image-fallback', root)
        const alert = fallback.querySelector('.kxed-alert')
        const rect = (el: Element) => {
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
    const expectClose = (actual: number, expected: number, label: string) => {
      expect(Math.abs(actual - expected) <= 1, `${label}: 应为 ${expected}，实为 ${actual}`).toBeTruthy()
    }

    for (const [name, fit] of [
      ['contain-tall-png', 'contain'],
      ['contain-tall-svg', 'contain'],
      ['contain-wide', 'contain'],
      ['contain-square', 'contain'],
      ['cover-tall', 'cover'],
    ]) {
      const m = await measure(name)
      expect(m.objectFit, name).toBe(fit)
      expectClose(m.frame.width, 224, `${name} frame.width`)
      expectClose(m.frame.height, 168, `${name} frame.height`)
      expectClose(m.img.width, 224, `${name} img.width`)
      expectClose(m.img.height, 168, `${name} img.height`)
    }

    for (const name of ['narrow-contain-tall', 'narrow-contain-wide']) {
      const m = await measure(name)
      expect(m.objectFit, name).toBe('contain')
      expectClose(m.frame.width, 160, `${name} frame.width`)
      expectClose(m.frame.height, 120, `${name} frame.height`)
      expectClose(m.img.width, 160, `${name} img.width`)
      expectClose(m.img.height, 120, `${name} img.height`)
    }

    const broken = await measure('fallback-alert')
    expect(broken.imgDisplay).toBe('none')
    expectClose(broken.frame.width, 224, 'fallback-alert frame.width')
    expectClose(broken.frame.height, 168, 'fallback-alert frame.height')
    expect(broken.alert && broken.alert.width > 100 && broken.alert.width <= 224, JSON.stringify(broken)).toBeTruthy()
  })
})
