import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, launch, open, within } from './support'

type Dimension = 'height' | 'width' | 'font-size' | 'min-height' | 'padding-top' | 'row-gap'

// /sizes 上每个接受 Size 的组件按 xs 到 xl 各渲染一遍：量出实际尺寸，xs、sm、md 逐档变大；按钮与输入类另有 lg、xl，与 SDUI.md 尺寸表逐档相等。
const [LIGHT, , MOBILE] = MODES
// 其余组件的 lg、xl 还没有专属几何，回落到 md：前三档逐档变大，lg、xl 不小于 md。
const TIERS = ['xs', 'sm', 'md']
const ALL_TIERS = [...TIERS, 'lg', 'xl']
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 每个组件量哪个元素的哪一维：线型进度量轨道高度，Descriptions 量条目行距，菜单面板收起时量菜单项的计算 min-height，Card 量头部高度与正文内边距，Rating 量星号字号，其余量自身盒子。
// 第四项是 docs/SDUI.md 尺寸表的逐档像素，五项的按 xs 到 xl 量，三项的按 xs、sm、md 量。
const CONTROL = [30, 36, 42, 50, 60]
const MEASURES: [component: string, selector: string, dimension: Dimension, expected?: number[]][] = [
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

it('带尺寸的组件逐档变大，按钮与输入类一直到 xl', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    for (const [component, selector, dimension, expected] of MEASURES) {
      const tiers: Record<string, number> = {}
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
      const values = names.map((tier) => defined(tiers[tier], tier))
      expect(defined(values[0]) > 0, summary).toBeTruthy()
      values.slice(1).forEach((value, index) => expect(defined(values[index]) < value, summary).toBeTruthy())
      if (expected) expect(values.map(Math.round), summary).toStrictEqual(expected)
      expect(defined(tiers.lg) >= defined(tiers.md) && defined(tiers.xl) >= defined(tiers.lg), summary).toBeTruthy()
    }
  })
})

it('同一行里同档的按钮与输入框等高', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    for (const tier of ALL_TIERS) {
      const heights = await page.locator(`[data-size-sample="pair-${tier}"]`).evaluate((row) => ['.kxed-button', '.kxed-input-wrap'].map((selector) => window.element(selector, row).getBoundingClientRect().height))
      expect(heights[0], `${tier}: ${heights.join()}`).toBe(heights[1])
    }
  })
})

// Card 与 Timeline 的档位只管自身：直接子元素里的控件变量回到 :root 的默认档。
it('Card 与 Timeline 的档位不传给里面的控件', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const heights = await page.evaluate(() => {
      const read = (element: Element) => getComputedStyle(element).getPropertyValue('--kxed-input-height').trim()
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
    expect(heights.root, summary).toBeTruthy()
    expect(heights.inner.card, summary).toBe(heights.root)
    expect(heights.inner.timeline, summary).toBe(heights.root)
  })
})

// 头部外框等于所在档的 --kxed-card-header-height-*，extra 里的默认档按钮不撑高头部：同一档带不带 extra 按钮一样高。
it('Card extra 里放默认档按钮时头部保持所在档的高度', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const heights = await page.evaluate(() => {
      const token = (name: string) => {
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
          const header = (component: string) => document.querySelector(`[data-size-sample="${component}-${tier}"] .kxed-card-header`)?.getBoundingClientRect().height
          const button = document.querySelector(`[data-size-sample="card-extra-${tier}"] .kxed-card-extra .kxed-button`)?.getBoundingClientRect().height
          return [tier, { plain: header('card'), extra: header('card-extra'), button, token: token(`--kxed-card-header-height-${step}`) }]
        }),
      )
    })
    const summary = JSON.stringify(heights)
    for (const { plain, extra, button, token } of Object.values(heights)) {
      expect(defined(button, '按钮') > 0, summary).toBeTruthy()
      expect(token > 0, summary).toBeTruthy()
      expect(Math.round(defined(plain, '头部')), summary).toBe(Math.round(token))
      expect(Math.round(defined(extra, 'extra 头部')), summary).toBe(Math.round(defined(plain, '头部')))
    }
  })
})

// 没有标题时 extra 是头部唯一的子元素，仍贴头部行尾的内边距；卡片改成从右到左书写时贴左端。正文比按钮宽，卡片宽度不等于 extra 宽度。
it('没有标题时两种书写方向下 extra 都贴在卡片头部行尾', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const edges = await page.evaluate(() =>
      ['xs', 'sm', 'md'].flatMap((tier) => {
        const card = window.element(`[data-size-sample="card-extra-only-${tier}"] .kxed-card`)
        const measure = (direction: string) => {
          card.dir = direction
          const header = window.element('.kxed-card-header', card)
          const style = getComputedStyle(header)
          const box = header.getBoundingClientRect()
          const extra = window.element('.kxed-card-extra', card).getBoundingClientRect()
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
      expect(gap, summary).toBe(0)
      expect(spare > 0, summary).toBeTruthy()
    }
  })
})

// Panel 顶栏同一行的控件取同一档：租户切换、用户菜单与主题切换的外框等高。
it('面板顶栏同一行的控件等高', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const boxes = await page.evaluate(() => Object.fromEntries(['.kxed-tenant-switcher-trigger', '.kxed-user-menu-trigger', '.kxed-theme-switch'].map((selector) => [selector, window.element(`.kxed-panel-topbar ${selector}`).getBoundingClientRect().toJSON() as DOMRect])))
    const heights = Object.values(boxes).map((box) => box.height)
    expect(
      heights.every((height) => height > 0),
      JSON.stringify(boxes),
    ).toBeTruthy()
    expect(new Set(heights.map(Math.round)).size, JSON.stringify(boxes)).toBe(1)
  })
})

// 侧栏收起键贴在侧栏底部，图标与菜单图标同列；收起后仍在原列，窄屏的抽屉里没有它，顶栏三线键接手。
it('侧栏收起键在底部图标列，窄屏时让位给三线键', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const button = page.locator('.kxed-panel-sidebar-collapse button')
    const burger = page.locator('.kxed-panel-toggle')
    const layout = () =>
      page.evaluate(() => {
        const box = (selector: string) => window.element(`.kxed-panel-sidebar${selector}`).getBoundingClientRect()
        const icon = box('-collapse .kxed-nav-item-icon')
        return { sidebar: box('').width, middle: icon.left + icon.width / 2, bottom: box('').bottom - box('-collapse').bottom, viewport: innerHeight - box('').bottom }
      })
    expect(await burger.isVisible()).toBe(false)
    const expanded = await layout()
    expect(expanded.bottom >= 0 && expanded.bottom <= 16 && expanded.viewport === 0, JSON.stringify(expanded)).toBeTruthy()
    await button.click()
    await page.waitForFunction(() => window.element('.kxed-panel-sidebar').getBoundingClientRect().width < 65)
    const folded = await layout()
    expect(folded.middle, JSON.stringify({ expanded, folded })).toBe(expanded.middle)
    expect(Math.abs(folded.middle - folded.sidebar / 2) <= 1, JSON.stringify(folded)).toBeTruthy()
    expect([await button.getAttribute('aria-label'), await button.getAttribute('aria-expanded')]).toStrictEqual(['Expand sidebar', 'false'])
    await page.setViewportSize({ width: 390, height: 844 })
    await burger.click()
    await page.waitForFunction(() => window.element('.kxed-panel').dataset.kxedDrawer === 'open')
    expect(await button.isVisible()).toBe(false)
  })
})

// 带块方向内边距与底边的头部按 border-box 计算：顶栏与侧栏分组标题的外框等于各自的几何 token。
it('面板顶栏与侧栏分组标题的高度等于各自的 token', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const boxes = await page.evaluate(() => {
      const token = (name: string) => {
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
        sidebar: group?.closest('.kxed-panel-sidebar')?.getBoundingClientRect(),
        groupToken: token('--kxed-row-height-dense'),
      }
    })
    const summary = JSON.stringify(boxes)
    expect(boxes.topbarToken > 0 && boxes.groupToken > 0, summary).toBeTruthy()
    const group = defined(boxes.group, '分组标题')
    expect(Math.round(defined(boxes.topbar, '顶栏')), summary).toBe(Math.round(boxes.topbarToken))
    expect(Math.round(group.height), summary).toBe(Math.round(boxes.groupToken))
    expect(group.right <= defined(boxes.sidebar, '侧栏').right, summary).toBeTruthy()
  })
})

it('抽屉头部高度等于它的 token', async () => {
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
    expect(boxes.token > 0 && defined(boxes.close, '关闭键') > 0, summary).toBeTruthy()
    expect(Math.round(defined(boxes.header, '抽屉头部')), summary).toBe(Math.round(boxes.token))
  })
})

// Card 头部没有块方向内边距，标题只占一行：375 宽下超长标题截断成省略号，头部仍等于所在档的 token，全文留在 title 属性里。
it('超长卡片标题截断成一行，头部保持所在档的高度', async () => {
  await within(await open(browser, '/sizes', MOBILE), async (page) => {
    const samples = await page.evaluate(() => {
      const token = (name: string) => {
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
            header: title?.parentElement?.getBoundingClientRect().height,
            token: token(`--kxed-card-header-height-${step}`),
          }
        }),
      )
    })
    const summary = JSON.stringify(samples)
    for (const { tooltip, cut, header, token } of samples) {
      expect(token > 0, summary).toBeTruthy()
      expect(tooltip, summary).toBeTruthy()
      expect(cut, summary).toBeTruthy()
      expect(Math.round(defined(header, '头部')), summary).toBe(Math.round(token))
    }
  })
})

// 忙碌加载圈的边长跟着按钮高度走，紧凑档按自己的高度算。
it('忙碌按钮的加载圈尺寸按按钮高度计算', async () => {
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
          return [tier, height] as const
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
    ] as const) {
      expect(Math.abs(defined(spinners[tier], tier) - height / 1.8) < 0.5, `${tier}: ${summary}`).toBeTruthy()
    }
  })
})
