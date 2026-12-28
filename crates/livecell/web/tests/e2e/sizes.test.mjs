import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// /sizes 上每个接受 Size 的组件按 xs 到 xl 各渲染一遍：量出实际尺寸，xs、sm、md 逐档变大；按钮与输入类另有 lg、xl，与 SDUI.md 尺寸表逐档相等。
const [LIGHT, , MOBILE] = MODES
// 其余组件的 lg、xl 还没有专属几何，回落到 md：前三档逐档变大，lg、xl 不小于 md。
const TIERS = ['xs', 'sm', 'md']
const ALL_TIERS = [...TIERS, 'lg', 'xl']
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 每个组件量哪个元素的哪一维：线型进度量轨道高度，Descriptions 量条目行距，菜单面板收起时量菜单项的计算 min-height，Card 量头部高度与正文内边距，Rating 量星号字号，其余量自身盒子。
// 第四项是 docs/SDUI.md 尺寸表的逐档像素，五项的按 xs 到 xl 量，三项的按 xs、sm、md 量。
const CONTROL = [30, 36, 42, 50, 60]
/** @type {Array<[component: string, selector: string, dimension: string, expected?: number[]]>} */
const MEASURES = [
  ['button', '.kxed-button', 'height', CONTROL],
  ['button-compact', '.kxed-button', 'height', [22, 26, 30, 34, 40]],
  ['action-icon', '.kxed-action-icon', 'height', [18, 22, 28, 34, 44]],
  ['action-icon-input', '.kxed-action-icon', 'height', [30, 36, 42, 50, 60]],
  ['input', '.kxed-input-wrap', 'height', CONTROL],
  ['pagination', '.kxed-pagination-item', 'height', [22, 26, 32, 38, 44]],
  ['skeleton', '.kxed-skeleton-input', 'height', CONTROL],
  ['segmented', '.kxed-segmented', 'height', CONTROL],
  ['wizard', '.kxed-wizard-step-icon', 'width', [34, 36, 42, 48, 52]],
  ['rating', '.kxed-rating-star', 'font-size', [14, 18, 20, 28, 32]],
  ['select-chevron', '.kxed-combobox-chevron svg', 'width', [14, 18, 20, 24, 28]],
  ['tabs', '.kxed-tab', 'height'],
  ['collapse', '.kxed-collapse-header', 'height'],
  ['menu', '.kxed-menu-panel .kxed-menu-item', 'min-height'],
  ['burger', '.kxed-burger', 'width', [22, 28, 34, 44, 52]],
  ['close-button', '.kxed-close-button', 'height', [18, 22, 28, 34, 44]],
  ['close-button-transparent', '.kxed-close-button', 'height', [18, 22, 28, 34, 44]],
  ['badge', '.kxed-badge', 'height', [16, 18, 20, 26, 32]],
  ['tag', '.kxed-tag', 'height', [18, 22, 25, 28, 32]],
  ['avatar', '.kxed-avatar', 'width', [16, 26, 38, 56, 84]],
  ['spin', '.kxed-spin-dot', 'width'],
  ['progress-line', '.kxed-progress-track', 'height'],
  ['progress-circle', '.kxed-progress', 'width'],
  ['progress-dashboard', '.kxed-progress', 'width'],
  ['ring', '.kxed-ring-progress', 'width'],
  ['descriptions', '.kxed-infolist', 'font-size', [12, 14, 16, 18, 20]],
  ['card', '.kxed-card-header', 'height'],
  ['card', '.kxed-card-body', 'padding-top'],
  ['card-extra', '.kxed-card-header', 'height'],
  ['timeline', '.kxed-timeline-dot', 'width'],
]

test('every sized component grows tier by tier and buttons and inputs go up to xl', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    for (const [component, selector, dimension, expected] of MEASURES) {
      const tiers = {}
      const names = expected?.length === ALL_TIERS.length ? ALL_TIERS : TIERS
      for (const tier of ALL_TIERS) {
        tiers[tier] = await page
          .locator(`[data-size-sample="${component}-${tier}"] ${selector}`)
          .first()
          .evaluate((element, name) => {
            // Spin 的点在旋转，外接盒随角度变化，先取消动画再量。
            for (const animation of element.getAnimations({ subtree: true })) animation.cancel()
            if (name === 'row-gap') return Number.parseFloat(getComputedStyle(element).rowGap)
            if (name === 'min-height') return Number.parseFloat(getComputedStyle(element).minHeight)
            if (name === 'padding-top') return Number.parseFloat(getComputedStyle(element).paddingTop)
            if (name === 'font-size') return Number.parseFloat(getComputedStyle(element).fontSize)
            return element.getBoundingClientRect()[name]
          }, dimension)
      }
      const summary = `${component} ${dimension}: ${JSON.stringify(tiers)}`
      const values = names.map((tier) => tiers[tier])
      assert.ok(values[0] > 0, summary)
      values.slice(1).forEach((value, index) => assert.ok(values[index] < value, summary))
      if (expected) assert.deepEqual(values.map(Math.round), expected, summary)
      assert.ok(tiers.lg >= tiers.md && tiers.xl >= tiers.lg, summary)
    }
  })
})

test('a button and an input of the same tier are equally tall in one row', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    for (const tier of ALL_TIERS) {
      const heights = await page.locator(`[data-size-sample="pair-${tier}"]`).evaluate((row) => ['.kxed-button', '.kxed-input-wrap'].map((selector) => row.querySelector(selector).getBoundingClientRect().height))
      assert.equal(heights[0], heights[1], `${tier}: ${heights}`)
    }
  })
})

// Card 与 Timeline 的档位只管自身：直接子元素里的控件变量回到 :root 的默认档。
test('card and timeline sizes do not reach the controls inside them', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const heights = await page.evaluate(() => {
      const read = (element) => getComputedStyle(element).getPropertyValue('--kxed-input-height').trim()
      const root = read(document.documentElement)
      const inner = Object.fromEntries(
        ['card', 'timeline'].map((component) => {
          const child = document.querySelector(`[data-size-sample="${component}-xs"] .kxed-${component}[data-kxed-size="xs"] > *`)
          return [component, child ? read(child) : null]
        }),
      )
      return { root, inner }
    })
    const summary = JSON.stringify(heights)
    assert.ok(heights.root, summary)
    assert.equal(heights.inner.card, heights.root, summary)
    assert.equal(heights.inner.timeline, heights.root, summary)
  })
})

// 头部外框等于所在档的 --kxed-card-header-height-*，extra 里的默认档按钮不撑高头部：同一档带不带 extra 按钮一样高。
test('a default button in the card extra keeps the header at the height of its tier', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const heights = await page.evaluate(() => {
      const token = (name) => {
        const probe = document.createElement('div')
        probe.style.height = `var(${name})`
        document.body.append(probe)
        const height = probe.getBoundingClientRect().height
        probe.remove()
        return height
      }
      const tokens = { xs: 'xs', sm: 'sm', md: 'md' }
      return Object.fromEntries(
        Object.entries(tokens).map(([tier, step]) => {
          const header = (component) => document.querySelector(`[data-size-sample="${component}-${tier}"] .kxed-card-header`)?.getBoundingClientRect().height
          const button = document.querySelector(`[data-size-sample="card-extra-${tier}"] .kxed-card-extra .kxed-button`)?.getBoundingClientRect().height
          return [tier, { plain: header('card'), extra: header('card-extra'), button, token: token(`--kxed-card-header-height-${step}`) }]
        }),
      )
    })
    const summary = JSON.stringify(heights)
    for (const { plain, extra, button, token } of Object.values(heights)) {
      assert.ok(button > 0, summary)
      assert.ok(token > 0, summary)
      assert.equal(Math.round(plain), Math.round(token), summary)
      assert.equal(Math.round(extra), Math.round(plain), summary)
    }
  })
})

// 没有标题时 extra 是头部唯一的子元素，仍贴头部行尾的内边距；卡片改成从右到左书写时贴左端。正文比按钮宽，卡片宽度不等于 extra 宽度。
test('an extra without a title sits at the end of the card header in both writing directions', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const edges = await page.evaluate(() =>
      ['xs', 'sm', 'md'].flatMap((tier) => {
        const card = document.querySelector(`[data-size-sample="card-extra-only-${tier}"] .kxed-card`)
        const measure = (direction) => {
          card.dir = direction
          const header = card.querySelector('.kxed-card-header')
          const style = getComputedStyle(header)
          const box = header.getBoundingClientRect()
          const extra = card.querySelector('.kxed-card-extra').getBoundingClientRect()
          const gap = direction === 'rtl' ? extra.left - (box.left + Number.parseFloat(style.paddingLeft)) : box.right - Number.parseFloat(style.paddingRight) - extra.right
          const content = box.width - Number.parseFloat(style.paddingLeft) - Number.parseFloat(style.paddingRight)
          return { tier, direction, gap: Math.round(gap), spare: Math.round(content - extra.width) }
        }
        const measured = [measure('ltr'), measure('rtl')]
        card.removeAttribute('dir')
        return measured
      }),
    )
    const summary = JSON.stringify(edges)
    for (const { gap, spare } of edges) {
      assert.equal(gap, 0, summary)
      assert.ok(spare > 0, summary)
    }
  })
})

// Panel 顶栏同一行的控件取同一档：租户切换、用户菜单与主题切换的外框等高。
test('every control in the panel topbar row has the same height', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const boxes = await page.evaluate(() => Object.fromEntries(['.kxed-tenant-switcher-trigger', '.kxed-user-menu-trigger', '.kxed-theme-switch'].map((selector) => [selector, document.querySelector(`.kxed-panel-topbar ${selector}`)?.getBoundingClientRect().toJSON()])))
    const heights = Object.values(boxes).map((box) => box.height)
    assert.ok(
      heights.every((height) => height > 0),
      JSON.stringify(boxes),
    )
    assert.equal(new Set(heights.map(Math.round)).size, 1, JSON.stringify(boxes))
  })
})

// 侧栏收起键贴在侧栏底部，图标与菜单图标同列；收起后仍在原列，窄屏的抽屉里没有它，顶栏三线键接手。
test('the sidebar collapse button sits at the bottom in the icon column and gives way to the burger on narrow screens', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const button = page.locator('.kxed-panel-sidebar-collapse button')
    const burger = page.locator('.kxed-panel-toggle')
    const layout = () =>
      page.evaluate(() => {
        const box = (selector) => document.querySelector(`.kxed-panel-sidebar${selector}`).getBoundingClientRect()
        const icon = box('-collapse .kxed-nav-item-icon')
        return { sidebar: box('').width, middle: icon.left + icon.width / 2, bottom: box('').bottom - box('-collapse').bottom, viewport: innerHeight - box('').bottom }
      })
    assert.equal(await burger.isVisible(), false)
    const expanded = await layout()
    assert.ok(expanded.bottom >= 0 && expanded.bottom <= 16 && expanded.viewport === 0, JSON.stringify(expanded))
    await button.click()
    await page.waitForFunction(() => document.querySelector('.kxed-panel-sidebar').getBoundingClientRect().width < 65)
    const folded = await layout()
    assert.equal(folded.middle, expanded.middle, JSON.stringify({ expanded, folded }))
    assert.ok(Math.abs(folded.middle - folded.sidebar / 2) <= 1, JSON.stringify(folded))
    assert.deepEqual([await button.getAttribute('aria-label'), await button.getAttribute('aria-expanded')], ['Expand sidebar', 'false'])
    await page.setViewportSize({ width: 390, height: 844 })
    await burger.click()
    await page.waitForFunction(() => document.querySelector('.kxed-panel').dataset.kxedDrawer === 'open')
    assert.equal(await button.isVisible(), false)
  })
})

// 带块方向内边距与底边的头部按 border-box 计算：顶栏与侧栏分组标题的外框等于各自的几何 token。
test('the panel topbar and the sidebar group headers are as tall as their tokens', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const boxes = await page.evaluate(() => {
      const token = (name) => {
        const probe = document.body.appendChild(document.createElement('div'))
        probe.style.height = `var(${name})`
        const height = probe.getBoundingClientRect().height
        probe.remove()
        return height
      }
      const group = document.querySelector('.kxed-navigation .kxed-nav-group-header')
      return {
        topbar: document.querySelector('.kxed-panel-topbar')?.getBoundingClientRect().height,
        topbarToken: token('--kxed-topbar-height'),
        group: group?.getBoundingClientRect(),
        sidebar: group?.closest('.kxed-panel-sidebar').getBoundingClientRect(),
        groupToken: token('--kxed-row-height-dense'),
      }
    })
    const summary = JSON.stringify(boxes)
    assert.ok(boxes.topbarToken > 0 && boxes.groupToken > 0, summary)
    assert.equal(Math.round(boxes.topbar), Math.round(boxes.topbarToken), summary)
    assert.equal(Math.round(boxes.group.height), Math.round(boxes.groupToken), summary)
    assert.ok(boxes.group.right <= boxes.sidebar.right, summary)
  })
})

test('the drawer header is as tall as its token', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit shipment' })
    await dialog.waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    const boxes = await dialog.evaluate((panel) => {
      const probe = document.body.appendChild(document.createElement('div'))
      probe.style.height = 'var(--kxed-drawer-header-height)'
      const token = probe.getBoundingClientRect().height
      probe.remove()
      return { header: panel.querySelector('.kxed-drawer-header')?.getBoundingClientRect().height, close: panel.querySelector('.kxed-drawer-close')?.getBoundingClientRect().height, token }
    })
    const summary = JSON.stringify(boxes)
    assert.ok(boxes.token > 0 && boxes.close > 0, summary)
    assert.equal(Math.round(boxes.header), Math.round(boxes.token), summary)
  })
})

// Card 头部没有块方向内边距，标题只占一行：375 宽下超长标题截断成省略号，头部仍等于所在档的 token，全文留在 title 属性里。
test('a long card title is cut to one line and keeps the header at the height of its tier', async () => {
  await within(await open(browser, '/sizes', MOBILE), async (page) => {
    const samples = await page.evaluate(() => {
      const token = (name) => {
        const probe = document.body.appendChild(document.createElement('div'))
        probe.style.height = `var(${name})`
        const height = probe.getBoundingClientRect().height
        probe.remove()
        return height
      }
      const tokens = { xs: 'xs', sm: 'sm', md: 'md' }
      return Object.entries(tokens).flatMap(([tier, step]) =>
        ['card', 'card-extra'].map((component) => {
          const title = document.querySelector(`[data-size-sample="${component}-${tier}"] .kxed-card-title`)
          const full = title?.textContent
          const tooltip = title?.getAttribute('title')
          if (title) title.textContent = `${full} `.repeat(40)
          return {
            sample: `${component}-${tier}`,
            tooltip: tooltip === full,
            cut: title ? title.scrollWidth > title.clientWidth : false,
            header: title?.parentElement.getBoundingClientRect().height,
            token: token(`--kxed-card-header-height-${step}`),
          }
        }),
      )
    })
    const summary = JSON.stringify(samples)
    for (const { tooltip, cut, header, token } of samples) {
      assert.ok(token > 0, summary)
      assert.ok(tooltip, summary)
      assert.ok(cut, summary)
      assert.equal(Math.round(header), Math.round(token), summary)
    }
  })
})

// 忙碌加载圈的边长跟着按钮高度走，紧凑档按自己的高度算。
test('the busy button loader is sized from the button height', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const spinners = await page.evaluate(() =>
      Object.fromEntries(
        ['xs', 'sm', 'md', 'compact-xs'].map((tier) => {
          const button = document.body.appendChild(document.createElement('button'))
          button.className = 'kxed-button'
          button.dataset.kxedSize = tier
          button.setAttribute('aria-busy', 'true')
          const height = Number.parseFloat(getComputedStyle(button, '::before').height)
          button.remove()
          return [tier, height]
        }),
      ),
    )
    const summary = JSON.stringify(spinners)
    // 加载圈边长是按钮高度的 1/1.8：xs 30px、sm 36px、md 42px、compact-xs 22px。
    for (const [tier, height] of [
      ['xs', 30],
      ['sm', 36],
      ['md', 42],
      ['compact-xs', 22],
    ]) {
      assert.ok(Math.abs(spinners[tier] - height / 1.8) < 0.5, `${tier}: ${summary}`)
    }
  })
})
