import { readFileSync } from 'node:fs'
import type { Browser, ViewportSize } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function layout<T>(style: string | string[], body: string, read: () => T, viewport?: ViewportSize) {
  const head = [...new Set(['tokens', 'tokens-components', 'livecell', 'input'].concat(style))].map((name) => `<style>${readFileSync(ASSETS + name + '.css', 'utf8')}</style>`).join('')
  const { page, close, failures } = await openPage(browser, body, { head, runtime: false, viewport })
  try {
    const result = await page.evaluate(read)
    expect(await failures()).toStrictEqual([])
    return result
  } finally {
    await close()
  }
}

it('窄表页签只标记当前项，各项保持单行且可横向滚动', async () => {
  const tabs = [0, 1, 2]
  const body = tabs.map((active) => `<div class="kxed-table-tabs" style="width:140px">${tabs.map((index) => `<button class="kxed-table-tab" aria-selected="${active === index}">Results ${index}<span class="kxed-table-tab-badge">12</span></button>`).join('')}</div>`).join('')
  const rows = await layout('tables', body, () =>
    Array.from(document.querySelectorAll('.kxed-table-tabs'), (row) => ({
      selected: Array.from(row.children, (tab) => getComputedStyle(tab).borderBottomColor !== 'rgba(0, 0, 0, 0)'),
      scroll: row.scrollWidth > row.clientWidth && getComputedStyle(row).overflowX === 'auto',
      tops: Array.from(row.querySelectorAll<HTMLElement>(':scope > *'), (tab) => tab.offsetTop),
    })),
  )
  for (const [active, row] of rows.entries()) {
    expect(row.selected).toStrictEqual(tabs.map((index) => index === active))
    expect(row.scroll).toBeTruthy()
    expect(new Set(row.tops).size).toBe(1)
  }
})

it('表格使用细滚动条，仅当内容更宽时横向溢出', async () => {
  const widths = [80, 240, 480]
  const body = widths.map((width) => `<div class="kxed-table-scroll" style="width:240px"><table style="width:${width}px"><tr><td>ID</td></tr></table></div>`).join('')
  const rows = await layout('tables', body, () =>
    Array.from(document.querySelectorAll('.kxed-table-scroll'), (row) => {
      const style = getComputedStyle(row)
      return [style.overflowX, style.scrollbarWidth, style.scrollbarColor === 'auto', row.scrollWidth > row.clientWidth]
    }),
  )
  expect(rows).toStrictEqual(widths.map((width) => ['auto', 'thin', false, width > 240]))
})

it('信息列表里短代码和长代码都铺满值所在的列，长行只在代码框内滚动', async () => {
  const body = ['A', 'x'.repeat(400)].map((code) => `<div class="kxed-infolist-entry-value" style="width:320px"><pre class="kxed-infolist-code">${code}</pre><button data-kxed-copy-button>Copy</button></div>`).join('')
  const rows = await layout('infolist', body, () =>
    Array.from(document.querySelectorAll('pre'), (code) => {
      const outer = window.defined(code.parentElement)
      return [code.offsetWidth, code.scrollWidth > code.clientWidth, outer.scrollWidth > outer.clientWidth]
    }),
  )
  expect(rows).toStrictEqual([
    [320, false, false],
    [320, true, false],
  ])
})

it('双列详情中的代码块在普通条目前后都独占整行', async () => {
  const entry = (value: string) => `<div class="kxed-infolist-entry"><dd class="kxed-infolist-entry-value">${value}</dd></div>`
  const code = entry('<pre class="kxed-infolist-code">{"key":true}</pre>')
  const body = [code + entry('A'), entry('B') + code].map((items) => `<dl class="kxed-infolist kxed-infolist-columns" style="width:640px;grid-template-columns:repeat(2,minmax(0,1fr))">${items}</dl>`).join('')
  const rows = await layout('infolist', body, () => Array.from(document.querySelectorAll('pre'), (code) => window.defined(code.closest<HTMLElement>('.kxed-infolist-entry')).offsetWidth))
  expect(rows).toStrictEqual([640, 640])
})

it('密码显隐按钮每次切换只留下对应图标', async () => {
  const body = '<button class="kxed-reveal-toggle"><svg class="kxed-icon-eye"></svg><svg class="kxed-icon-eye-off"></svg></button>'
  const rows = await layout('livecell', body, () => {
    const button = window.element('button')
    return [false, true, false].map((pressed) => {
      button.setAttribute('aria-pressed', String(pressed))
      return Array.from(button.children, (icon) => icon.getClientRects().length > 0)
    })
  })
  expect(rows).toStrictEqual([
    [true, false],
    [false, true],
    [true, false],
  ])
})

it('数值框在不同尺寸下都使用等宽数字', async () => {
  const sizes = ['xs', 'sm', 'md', 'lg', 'xl']
  const body = sizes.map((size) => `<div class="kxed-input-wrap" data-kxed-size="${size}"><input class="kxed-input"></div>`).join('')
  const rows = await layout('number-input', body, () =>
    Array.from(document.querySelectorAll('input'), (input) => {
      const wrap = window.defined(input.parentElement)
      return Array.from({ length: 12 }, (_, n) => {
        input.value = String((n - 6) / 10)
        wrap.toggleAttribute('data-livecell-number-input', n % 3 !== 0)
        return getComputedStyle(input).fontVariantNumeric
      })
    }),
  )
  for (const row of rows) row.forEach((variant, n) => expect(variant === 'tabular-nums').toBe(n % 3 !== 0))
})

it('两步验证二维码在浅色和深色父级中都保持白底黑码，窄屏不越界', async () => {
  const widths = Array.from({ length: 11 }, (_, n) => 80 + 23 * n)
  const body = widths.map((width, i) => `<div style="color-scheme:${i % 2 ? 'dark' : 'light'};color:rgb(${i * 22},90,100);width:${width}px"><div class="kxed-totp-qr"><svg width="800"></svg></div></div>`).join('')
  const rows = await layout('account-page', body, () =>
    Array.from(document.querySelectorAll('svg'), (svg) => {
      const outer = window.defined(svg.parentElement)
      const style = getComputedStyle(outer)
      const available = outer.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
      return [style.backgroundColor, getComputedStyle(svg).color, svg.getBoundingClientRect().width, available] as const
    }),
  )
  for (const [background, ink, width, available] of rows) {
    expect(background).toBe('rgb(255, 255, 255)')
    expect(ink).toBe('rgb(0, 0, 0)')
    expect(width).toBe(Math.min(available, 11 * 16))
  }
})

it('滑块填充方向服从最近一层文字方向，拇指停在填充条的末端', async () => {
  const slider = '<div class="kxed-slider-root kxed-slider-filled" style="--kxed-slider-fill:30%"><div class="kxed-slider-track"><div class="kxed-slider-bar"></div><div class="kxed-slider-thumb"></div></div></div>'
  const body = `<div dir="rtl">${slider}<div dir="ltr">${slider}</div></div><div dir="ltr">${slider}<div dir="rtl">${slider}</div></div>`
  const rows = await layout('slider', body, () =>
    Array.from(document.querySelectorAll('.kxed-slider-root'), (item) => {
      const [root, bar, thumb] = [item, ...item.querySelectorAll('.kxed-slider-bar, .kxed-slider-thumb')].map((el) => el.getBoundingClientRect())
      const side = Math.abs(bar.left - root.left) < 1 ? 'left' : Math.abs(bar.right - root.right) < 1 ? 'right' : 'none'
      const end = side === 'left' ? bar.right : bar.left
      return [side, Math.abs(thumb.left + thumb.width / 2 - end) < 1]
    }),
  )
  expect(rows).toStrictEqual([
    ['right', true],
    ['left', true],
    ['left', true],
    ['right', true],
  ])
})

it('明暗两档中，空闲和已应用的范围筛选值颜色不同', async () => {
  const body = ['light', 'dark'].map((scheme) => `<button class="kxed-light-filter-trigger" style="color-scheme:${scheme}"><span class="kxed-light-filter-value"></span></button>`).join('')
  const rows = await layout('filter-light', body, () =>
    Array.from(document.querySelectorAll('button'), (button) =>
      Array.from({ length: 12 }, (_, n) => {
        const item = window.defined(button.firstElementChild)
        item.textContent = String(n)
        item.toggleAttribute('data-kxed-idle', n % 3 === 1)
        button.style.setProperty('--kxed-muted', `rgb(12, ${n * 17}, 44)`)
        return [getComputedStyle(item).color, getComputedStyle(button).color]
      }),
    ),
  )
  for (const row of rows) row.forEach(([actual, label], n) => expect(actual).toBe(n % 3 === 1 ? `rgb(12, ${n * 17}, 44)` : label))
})

it('错误页的请求编号可整段选中，长串按可用宽度折行', async () => {
  const body = [8, 36, 128].map((length) => `<div class="kxed-result-request-id" style="width:160px">ID<code>${'f'.repeat(length)}</code></div>`).join('')
  const rows = await layout('feedback', body, () => Array.from(document.querySelectorAll('code'), (code) => [getComputedStyle(code).userSelect, window.defined(code.parentElement).scrollWidth]))
  for (const row of rows) expect(row).toStrictEqual(['all', 160])
})

it('品牌图标不会超出应用切换器给定的方框', async () => {
  const sizes = [
    [100, 32],
    [32, 100],
    [80, 80],
  ]
  const body = sizes.map(([width, height]) => `<div class="kxed-fly"><span class="kxed-fly-app-icon"><svg width="${width}" height="${height}"></svg></span></div>`).join('')
  const rows = await layout('app-switcher', body, () =>
    Array.from(document.querySelectorAll('svg'), (svg) => {
      const outer = window.defined(svg.parentElement).getBoundingClientRect()
      const inner = svg.getBoundingClientRect()
      return inner.width > 0 && inner.height > 0 && inner.width <= outer.width && inner.height <= outer.height
    }),
  )
  expect(rows).toStrictEqual(sizes.map(() => true))
})

it('账户内容随容器收窄，宽屏限制在 72rem', async () => {
  const widths = [320, 700, 1600]
  const body = widths.map((width) => `<div style="width:${width}px"><div class="kxed-account-content">Account</div></div>`).join('')
  const rows = await layout('account-form', body, () => Array.from(document.querySelectorAll<HTMLElement>('.kxed-account-content'), (content) => content.offsetWidth))
  expect(rows).toStrictEqual(widths.map((width) => Math.min(width, 72 * 16)))
})

it('登录表单的提交键铺满一行，账户卡片的按钮只占自身宽度', async () => {
  const form = '<form class="kxed-account-form"><button type="submit">Save</button></form>'
  const body = ['simple-page', 'account-card'].flatMap((kind) => [1, 2, 3].map((count) => `<div class="kxed-fly"><div class="kxed-${kind}">${form.repeat(count)}</div></div>`)).join('')
  const rows = await layout(['account-form', 'admin'], body, () =>
    Array.from(document.forms, (form) => {
      const group = window.defined(form.parentElement)
      const full = group.classList.contains('kxed-simple-page') && group.children.length === 1
      const sizes = Array.from({ length: 6 }, (_, n) => {
        group.style.width = `${280 + 47 * n}px`
        return [form.clientWidth, window.element(':scope > *', form).offsetWidth]
      })
      return { full, sizes }
    }),
  )
  for (const { full, sizes } of rows) {
    for (const [available, width] of sizes) {
      expect(width === available).toBe(full)
      if (!full) expect(width).toBe(sizes[0][1])
    }
  }
})

it('账户页正副标题在两种书写方向下均保持居中', async () => {
  const body = Array.from({ length: 14 }, (_, n) => `<div dir="${n % 2 ? 'rtl' : 'ltr'}" class="kxed-account-page" style="width:${280 + n * 13}px"><h1 class="kxed-simple-page-heading">Login ${n}</h1><p class="kxed-simple-page-subheading">Continue ${'.'.repeat(n)}</p></div>`).join('')
  const offsets = await layout(['account-page', 'account-form'], body, () =>
    Array.from(document.querySelectorAll('h1,p'), (title) => {
      const range = document.createRange()
      range.selectNodeContents(title)
      const text = range.getBoundingClientRect()
      const box = title.getBoundingClientRect()
      return (text.left + text.right - box.left - box.right) / 2
    }),
  )
  for (const offset of offsets) expect(Math.abs(offset) <= 1, String(offset)).toBeTruthy()
})

it('窄屏展开搜索框时保留原宽，收起后同排工具不移动', async () => {
  const body = `<div class="kxed-panel-topbar"><div class="kxed-panel-topbar-end" style="display:flex"><div class="kxed-global-search"><input class="kxed-global-search-input"></div><button>Notify</button></div></div>`
  const offsets = await layout(
    'global-search',
    body,
    () => {
      const input = window.element('input')
      const left = () => window.element('button').offsetLeft
      const start = left()
      input.focus()
      const focused = left()
      input.blur()
      return [start, focused, left()]
    },
    { width: 390, height: 720 },
  )
  expect(new Set(offsets).size, offsets.join(',')).toBe(1)
})

it('半星控件在不同窄宽下折行后仍从低分排到高分', async () => {
  const stars = Array.from({ length: 10 }, (_, i) => `<label class="kxed-rating-star${i % 2 ? '' : ' kxed-rating-star-half'}" style="width:20px;height:24px">${i + 1}</label>`).join('')
  const body = [68, 92, 148].map((width) => `<div class="kxed-rating" data-kxed-half style="width:${width}px">${stars}</div>`).join('')
  const rows = await layout('rating', body, () =>
    Array.from(document.querySelectorAll('.kxed-rating'), (item) => {
      const ordered = Array.from(item.querySelectorAll<HTMLElement>(':scope > *')).sort((a, b) => a.offsetTop - b.offsetTop || a.offsetLeft - b.offsetLeft)
      const box = item.getBoundingClientRect()
      const inside = ordered.every((star) => {
        const rect = star.getBoundingClientRect()
        return rect.left >= box.left && rect.right <= box.right && rect.width > 0 && rect.height > 0
      })
      return [inside, ordered.map((star) => Number(star.textContent))]
    }),
  )
  for (const row of rows) expect(row).toStrictEqual([true, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]])
})

async function ratingSizes(sizes: string[]) {
  const body = sizes.map((size) => `<span data-kxed-size="${size}" style="font-size:var(--kxed-rating-size)"></span>`).join('')
  return layout('rating', body, () => Array.from(document.querySelectorAll('span'), (item) => Number.parseFloat(getComputedStyle(item).fontSize)))
}

it('评分控件从小号到大号依次增大，中号和大号分别至少为 20 和 24 像素', async () => {
  const [small, medium, large] = await ratingSizes(['sm', 'md', 'lg'])
  expect(small < medium && medium < large && medium >= 20 && large >= 24, `${small}/${medium}/${large}`).toBeTruthy()
})

it('评分控件从中号放到大号和加大号时不缩小', async () => {
  const sizes = await ratingSizes(['md', 'lg', 'xl'])
  expect(sizes).toStrictEqual([...sizes].sort((a, b) => a - b))
})

it('全宽内容区的普通表单和分步表单都随页面铺满', async () => {
  const widths = [700, 1280]
  const body = widths
    .map(
      (width) =>
        `<div class="kxed-fly"><div class="kxed-panel-content-inner" data-kxed-content-width="full" style="width:${width}px"><div class="kxed-resource-page"><div class="kxed-resource-page-body"><form class="kxed-resource-form"></form><form class="kxed-resource-form"><div class="kxed-wizard"></div></form></div></div></div></div>`,
    )
    .join('')
  const rows = await layout('admin', body, () => Array.from(document.forms, (form) => form.offsetWidth))
  expect(rows).toStrictEqual(widths.flatMap((width) => [width, width]))
})

it('预设日期在窄屏能折行且当前项不另铺底色', async () => {
  const presets = ['Last month', 'Last week', 'Today']
  const body = presets.map((picked) => `<div class="kxed-range-presets-sidebar" style="width:145px">${presets.map((preset) => `<button class="kxed-range-preset-item" aria-pressed="${picked === preset}">${preset}</button>`).join('')}</div>`).join('')
  const rows = await layout(
    'datetime',
    body,
    () =>
      Array.from(document.querySelectorAll('.kxed-range-presets-sidebar'), (item) => {
        const items = Array.from(item.querySelectorAll<HTMLElement>(':scope > *'))
        return [item.scrollWidth <= item.clientWidth, new Set(items.map((button) => button.offsetTop)).size > 1, items.map((button) => getComputedStyle(button).backgroundColor)] as const
      }),
    { width: 390, height: 720 },
  )
  for (const [inside, wrapped, colors] of rows) {
    expect(inside && wrapped).toBeTruthy()
    expect(new Set(colors).size).toBe(1)
  }
})

it('成功与警告实心按钮在明暗配色中都用白字', async () => {
  const body = ['light', 'dark'].map((scheme) => `<div style="color-scheme:${scheme}">${['warning', 'success'].map((tone) => `<button style="background:var(--kxed-${tone});color:var(--kxed-${tone}-fg)">${tone}</button>`).join('')}</div>`).join('')
  const rows = await layout('tokens', body, () =>
    Array.from({ length: 9 }, (_, n) => {
      if (n) document.documentElement.style.setProperty('--kxed-white', `rgb(${255 - n}, 255, ${255 - 2 * n})`)
      return Array.from(document.querySelectorAll('button'), (button) => getComputedStyle(button).color)
    }),
  )
  rows.forEach((colors, n) => expect(colors).toStrictEqual(Array(4).fill(`rgb(${255 - n}, 255, ${255 - 2 * n})`)))
})

it('默认主题从最小到最大五档圆角逐档加倍', async () => {
  const sizes = ['xs', 'sm', 'md', 'lg', 'xl']
  const body = sizes.map((size) => `<span style="border-radius:var(--kxed-radius-${size})"></span>`).join('')
  const corners = await layout('tokens', body, () => Array.from(document.querySelectorAll('span'), (item) => Number.parseFloat(getComputedStyle(item).borderTopLeftRadius)))
  expect(corners).toStrictEqual([2, 4, 8, 16, 32])
})
