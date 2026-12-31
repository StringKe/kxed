import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { launchBrowser } from '#tests/real-browser'
import type { RichTextConfig } from '../config'
import { field, formPage, toHtml, toolButton, toRich, within } from './richtext-page'

// 用例用到的 Jodit 实例接口。
interface JoditProbe {
  confirm(message: string, title: string, callback: () => void): unknown
  message: Record<'info' | 'error' | 'success', (text: string) => void>
}

type ProbeWindow = typeof window & { Jodit: { instances: Record<string, JoditProbe> } }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const VALUE = '<p>abc</p>'
const LONG = Array.from({ length: 40 }, (_, index) => `<p>line ${index}</p>`).join('')
// 标签、属性、字符串、注释与内嵌的样式和脚本，代码框的每一类着色都出现。
const CODE = '<!-- note -->\n<div class="card" style="color: #fff; width: 10px">a &amp; b</div>\n<style>.a { margin: 1em auto }</style>\n<script>var n = 1; document.title = "x"</script>\n<table><tbody><tr><td>cell</td></tr></tbody></table>\n<p><img src="/media/a" width="60" height="60"></p>'

// 页签面板与折叠区收起时用 display: none 藏起字段，编辑器就在这种状态下建好。
const panel = (html: string) => `<div data-panel hidden>${html}</div>`
// 编辑器建好后还有延后的尺寸计算；用户切到这一页要晚得多，等它们在隐藏状态下跑完再显示。
async function reveal(page: Page) {
  await page.waitForTimeout(500)
  await page.evaluate(() => void (window.element('[data-panel]').hidden = false))
}
const conceal = (page: Page) => page.evaluate(() => void (window.element('[data-panel]').hidden = true))
const theme = (page: Page, value: string) => page.evaluate((next) => document.documentElement.setAttribute('data-kxed-theme', next), value)
const form = (config: Partial<RichTextConfig> = {}, value = VALUE) => formPage(panel(field('body', { value, config })))

// 工具栏、编辑区与状态栏首尾相接占满容器，正在用的编辑面占满编辑区；返回各部分的高度。
function geometry(page: Page) {
  return page.evaluate(() => {
    const container = window.element('.jodit-container')
    const box = (selector: string) => {
      const element = container.querySelector(selector)
      return element?.getClientRects().length ? element.getBoundingClientRect() : null
    }
    const outer = container.getBoundingClientRect()
    const toolbar = box('.jodit-toolbar__box')
    const workplace = window.defined(box('.jodit-workplace'), '编辑区')
    const status = box('.jodit-status-bar')
    const surface = window.defined(box('.ace_editor') ?? box('textarea.jodit-source__mirror') ?? box('iframe.jodit-wysiwyg_iframe'), '编辑面')
    const gaps = {
      aboveWorkplace: workplace.top - (toolbar?.bottom ?? outer.top),
      belowWorkplace: (status?.top ?? outer.bottom) - workplace.bottom,
      belowStatus: outer.bottom - (status?.bottom ?? outer.bottom),
      surface: workplace.height - surface.height,
    }
    return { gaps, height: outer.height, toolbar: toolbar?.height ?? 0, workplace: workplace.height, status: status?.height ?? 0 }
  })
}

async function expectFilled(page: Page, label: string) {
  const off = (result: Awaited<ReturnType<typeof geometry>>) => Object.values(result.gaps).some((gap) => Math.abs(gap) > 1.5)
  const deadline = Date.now() + 3_000
  let result = await geometry(page)
  while (off(result) && Date.now() < deadline) {
    await page.waitForTimeout(50)
    result = await geometry(page)
  }
  expect(!off(result), `${label}: ${JSON.stringify(result)}`).toBeTruthy()
  return result
}

it('在隐藏面板里建好的字段显示后，两种模式都撑满高度', async () => {
  await within(browser, form(), async (page) => {
    await reveal(page)
    const rich = await expectFilled(page, 'rich')
    expect(rich.height).toBe(480)
    await toHtml(page)
    expect((await expectFilled(page, 'html')).height).toBe(480)
    await conceal(page)
    // 藏着的时候窗口尺寸变化会让编辑器按零高重算一次。
    await page.setViewportSize({ width: 700, height: 800 })
    await page.waitForTimeout(400)
    await reveal(page)
    await expectFilled(page, 'html after a hidden resize')
    await toRich(page)
    await expectFilled(page, 'back to rich')
  })
})

it('隐藏状态下建好的矮编辑器，编辑区不超出设定高度', async () => {
  await within(browser, form({ options: { height: 260 } }, LONG), async (page) => {
    await reveal(page)
    expect((await expectFilled(page, 'rich')).height).toBe(260)
    await toHtml(page)
    expect((await expectFilled(page, 'html')).height).toBe(260)
  })
})

// 同一份配置的两个字段，一个建好时可见，一个建好时藏着。
for (const height of ['auto', 220]) {
  it(`height 为 ${height} 时，隐藏状态下建好的字段与可见时建好的尺寸一致`, async () => {
    const config = { options: { height } }
    await within(browser, formPage(field('first', { value: VALUE, config }) + panel(field('body', { value: VALUE, config }))), async (page) => {
      await reveal(page)
      const sizes = () =>
        page.evaluate(() =>
          Array.from(document.querySelectorAll<HTMLElement>('.jodit-container'), (container) => {
            const frame = window.element<HTMLIFrameElement>('iframe', container)
            return [container.offsetHeight, frame.offsetHeight, window.defined(frame.contentDocument).documentElement.scrollHeight] as const
          }),
        )
      await page.waitForTimeout(600)
      const [visible, built] = await sizes()
      expect(built).toStrictEqual(visible)
      const [, frameHeight, scrollHeight] = defined(built, '隐藏时建好的编辑器')
      expect(scrollHeight, '空编辑区不得出现滚动').toBe(frameHeight)
    })
  })
}

it('height 为 auto 且隐藏状态下建好时，随内容增高且不留空隙', async () => {
  await within(browser, form({ options: { height: 'auto' } }), async (page) => {
    await reveal(page)
    const short = await expectFilled(page, 'short')
    expect(short.height >= 200 && short.height < 320, `内容少时的高度：${short.height}`).toBeTruthy()
    await page.frameLocator('iframe.jodit-wysiwyg_iframe').locator('p').click()
    await page.keyboard.press('End')
    for (let line = 0; line < 20; line += 1) await page.keyboard.press('Enter')
    await page.waitForFunction(() => window.element('.jodit-container').offsetHeight > 500)
    await expectFilled(page, 'long')
    await toHtml(page)
    await expectFilled(page, 'html')
  })
})

it('height 为 auto 且设了上限时，长到上限为止，之后在编辑区内滚动', async () => {
  await within(browser, form({ options: { height: 'auto', maxHeight: 320 } }, LONG), async (page) => {
    await reveal(page)
    await page.waitForFunction(() => window.element('.jodit-container').offsetHeight === 320)
    await expectFilled(page, 'rich')
    await toHtml(page)
    expect((await geometry(page)).height <= 320).toBeTruthy()
  })
})

it('拖动缩放手柄、隐藏状态栏、无工具栏与全屏时，编辑器都保持撑满', async () => {
  await within(browser, form({ tools: ['bold', 'fullsize'] }), async (page) => {
    await reveal(page)
    await expectFilled(page, 'shown')
    const handle = defined(await page.locator('.jodit-editor__resize svg').boundingBox(), '缩放手柄的位置')
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
    await page.mouse.down()
    await page.mouse.move(handle.x + handle.width / 2, handle.y + 120, { steps: 4 })
    await page.mouse.up()
    const dragged = await expectFilled(page, 'dragged')
    expect(dragged.height > 560, `拖动后的高度：${dragged.height}`).toBeTruthy()
    await toolButton(page, 'fullsize').click()
    const full = await expectFilled(page, 'full screen')
    expect(full.height).toBe(defined(page.viewportSize(), '视口尺寸').height)
    await toolButton(page, 'fullsize').click()
    expect((await expectFilled(page, 'restored')).height).toBe(dragged.height)
  })
  await within(browser, form({ tools: [], options: { statusbar: false, allowResizeY: false } }), async (page) => {
    await reveal(page)
    const bare = await expectFilled(page, 'bare')
    expect([bare.toolbar, bare.status, bare.workplace]).toStrictEqual([0, 0, 480])
  })
})

// 可见的编辑器界面里：暗色主题下不能有浅色底，两种主题下文字与图标都要和底色分得开。
function unreadable(page: Page, dark: boolean) {
  return page.evaluate((isDark) => {
    const context = window.defined(Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true }))
    const rgba = (color: string) => {
      context.clearRect(0, 0, 1, 1)
      context.fillStyle = color
      context.fillRect(0, 0, 1, 1)
      return Array.from(context.getImageData(0, 0, 1, 1).data)
    }
    const over = (top: number[], bottom: number[]) => {
      const alpha = window.defined(top[3])
      return top.slice(0, 3).map((channel, index) => (channel * alpha + window.defined(bottom[index]) * (255 - alpha)) / 255)
    }
    const luminance = (color: number[]) => {
      const [r = 0, g = 0, b = 0] = color.map((channel) => (channel / 255 <= 0.03928 ? channel / 255 / 12.92 : ((channel / 255 + 0.055) / 1.055) ** 2.4))
      return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    const background = (element: Element) => {
      const layers: number[][] = []
      for (let node: Element | null = element; node; node = node.parentElement) {
        const color = rgba(getComputedStyle(node).backgroundColor)
        if (color[3]) layers.push(color)
        if (color[3] === 255) break
      }
      return layers.reduceRight((below, layer) => over(layer, below), rgba(getComputedStyle(document.body).getPropertyValue('--kxed-surface')).slice(0, 3))
    }
    const name = (element: Element) => `${element.tagName.toLowerCase()}.${(element.getAttribute('class') ?? '').split(' ').slice(0, 2).join('.')}`
    const found = new Set<string>()
    for (const element of document.querySelectorAll('.jodit-container, .jodit-container *, .jodit-box, .jodit-box *, .jodit-dialog, .jodit-dialog *')) {
      const style = getComputedStyle(element)
      if (!element.getClientRects().length || style.visibility === 'hidden' || element.closest('[disabled], .jodit-color-picker__color-item, .jodit-dialog__overlay, .jodit-ui-tooltip-container')) continue
      const fill = rgba(style.backgroundColor)
      if (isDark && fill[3] > 128 && luminance(fill.slice(0, 3)) > 0.4 && !element.matches('.ace_cursor, .jodit-ui-checkbox__switch-slider, .jodit-ui-checkbox__switch-slider *')) found.add(`light background on ${name(element)} ${style.backgroundColor}`)
      const text = Array.from(element.childNodes).some((node) => node.nodeType === 3 && node.textContent?.trim())
      const field = element.matches('input:not([type=checkbox], [type=file], [type=color]), select, textarea:not(.ace_text-input)')
      const icon = element.matches('svg') && element.getBoundingClientRect().width > 6 && !element.closest('.jodit-editor__resize')
      if (!text && !field && !icon) continue
      const paint = icon ? getComputedStyle(element.querySelector('path, rect, circle, polygon') ?? element).fill : style.color
      if (!paint.startsWith('rgb') && !paint.startsWith('color')) continue
      const below = background(element)
      const front = luminance(over(rgba(paint), below))
      const back = luminance(below)
      const ratio = (Math.max(front, back) + 0.05) / (Math.min(front, back) + 0.05)
      if (ratio < 2.5) found.add(`contrast ${ratio.toFixed(1)} on ${name(element)} ${paint}`)
    }
    return [...found]
  }, dark)
}

const closePopups = async (page: Page) => {
  await page.locator('#body-label').click()
  await page.locator('.jodit-popup').waitFor({ state: 'detached' })
}

for (const mode of ['light', 'dark']) {
  const dark = mode === 'dark'

  it(`${mode} 主题下编辑器外壳用主题底色，自身不带圆角与缝隙`, async () => {
    await within(browser, form(), async (page) => {
      await theme(page, mode)
      await reveal(page)
      const shell = await page.evaluate(() => {
        const style = (selector: string) => getComputedStyle(window.element(selector))
        const probe = document.body.appendChild(document.createElement('i'))
        probe.style.background = 'var(--kxed-surface)'
        const surface = getComputedStyle(probe).backgroundColor
        probe.remove()
        return {
          surface,
          fills: ['.jodit-container', '.jodit-toolbar__box', '.jodit-status-bar'].map((selector) => style(selector).backgroundColor),
          radii: ['.jodit-container', '.jodit-toolbar__box', '.jodit-status-bar'].map((selector) => style(selector).borderRadius),
        }
      })
      expect(shell.fills).toStrictEqual([shell.surface, shell.surface, shell.surface])
      expect(shell.radii).toStrictEqual(['0px', '0px', '0px'])
    })
  })

  it(`${mode} 主题下工具栏、浮层、对话框与代码框保持可读`, async () => {
    const tools = ['heading2', 'bold', 'textColor', 'link', 'image', 'table', 'undo']
    await within(browser, form({ tools, options: { sourceEditorNativeOptions: { showGutter: true } } }, CODE), async (page) => {
      await theme(page, mode)
      await reveal(page)
      await expectFilled(page, mode)
      const expectReadable = async (label: string) => expect(await unreadable(page, dark), label).toStrictEqual([])
      await expectReadable('toolbar')
      for (const tool of ['paragraph', 'brush', 'link', 'image', 'table']) {
        await toolButton(page, tool).click()
        await page.locator('.jodit-popup').waitFor()
        if (tool === 'table') await page.locator('.jodit-form__table-creator-box span').nth(12).hover()
        await expectReadable(tool)
        await closePopups(page)
      }
      await page.evaluate(() => void window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).confirm('message', 'title', () => {}))
      await page.locator('.jodit-dialog__panel').waitFor()
      await expectReadable('dialog')
      await page.keyboard.press('Escape')
      const content = page.frameLocator('iframe.jodit-wysiwyg_iframe')
      await content.locator('td').click()
      await page.locator('.jodit-popup').waitFor()
      await expectReadable('table cell')
      await closePopups(page)
      await content.locator('img').dblclick()
      await page.locator('.jodit-dialog__panel:visible').waitFor()
      await expectReadable('image properties')
      await page.locator('.jodit-dialog__panel:visible').getByText('Advanced', { exact: true }).click()
      const locked = await page.evaluate(() => [...document.querySelectorAll<HTMLInputElement>('.jodit-dialog input[disabled]')].filter((input) => input.offsetWidth).map((input) => getComputedStyle(input).backgroundColor))
      expect(locked.length > 0 && locked.every((color) => color !== 'rgb(240, 240, 240)'), JSON.stringify(locked)).toBeTruthy()
      await page.keyboard.press('Escape')
      await content.locator('.card').click()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.jodit-ui-search input').first().waitFor()
      await expectReadable('search')
      await page.keyboard.press('Escape')
      await page.evaluate(() => {
        const { message } = window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0])
        message.info('info')
        message.error('error')
        message.success('success')
      })
      await page.locator('.jodit-ui-message').nth(2).waitFor()
      await expectReadable('messages')
      await toHtml(page)
      await page.locator('.ace_line .ace_comment').first().waitFor()
      await expectReadable('code box')
      await page.locator('.ace_editor textarea').focus()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.ace_search').waitFor()
      await expectReadable('code search')
    })
  })
}

it('占位文字与手机宽度下的正文起点一致', async () => {
  await within(browser, formPage(field('body', { value: '' })), async (page) => {
    const placeholder = page.locator('.jodit-placeholder')
    await placeholder.waitFor()
    const boxes = await Promise.all([placeholder.boundingBox(), page.locator('iframe.jodit-wysiwyg_iframe').boundingBox()])
    const [text, frame] = [defined(boxes[0], '占位文字的位置'), defined(boxes[1], '编辑区的位置')]
    expect(text.x >= frame.x && text.x + text.width <= frame.x + frame.width + 1, JSON.stringify({ text, frame })).toBeTruthy()
  })
})

it('吸顶的工具栏在面板里停在顶栏下方，在对话框里贴边', async () => {
  const editor = field('body', { value: LONG, config: { options: { height: 1500 } } })
  const cases: [(html: string) => string, number][] = [
    [(html) => `<div class="kxed-panel">${html}</div>`, 56],
    [(html) => `<div class="kxed-panel"><div role="dialog">${html}</div></div>`, 0],
  ]
  for (const [wrap, expected] of cases) {
    await within(browser, formPage(wrap(editor)), async (page) => {
      await page.evaluate(() => window.scrollTo(0, 400))
      await page.locator('.jodit_sticky').waitFor()
      const top = await page.evaluate(() => window.element('.jodit-toolbar__box').getBoundingClientRect().top)
      expect(Math.abs(top - expected) < 2, String(top)).toBeTruthy()
    })
  }
})

it('图片条目在宽字段里排成一行，窄字段里说明输入框另起一行', async () => {
  const editor = field('body', { value: '<p><img src="/media/a.png" alt="x"></p>' })
  for (const [width, wraps] of [
    [700, false],
    [360, true],
  ] as const) {
    await within(browser, formPage(`<div style="width: ${width}px">${editor}</div>`), async (page) => {
      await page.locator('.kxed-richtext-image').waitFor()
      const below = await page.evaluate(() => window.element('.kxed-richtext-image-alt').getBoundingClientRect().top >= window.element('.kxed-richtext-image-actions').getBoundingClientRect().bottom)
      expect(below, `${width}px`).toBe(wraps)
    })
  }
})

it('图片名很长时，图片列表及其按钮仍在窄字段之内', async () => {
  const editor = field('body', { value: `<p><img src="/media/${'a'.repeat(120)}"></p>` })
  await within(browser, formPage(`<div style="width: 300px">${editor}</div>`), async (page) => {
    await page.locator('.kxed-richtext-image').waitFor()
    const size = await page.evaluate(() => {
      const list = window.element('.kxed-richtext-images')
      const right = Math.max(...Array.from(list.querySelectorAll('button'), (button) => button.getBoundingClientRect().right))
      return { scroll: list.scrollWidth, client: list.clientWidth, right, edge: list.getBoundingClientRect().right }
    })
    expect(size.scroll <= size.client && size.right <= size.edge, JSON.stringify(size)).toBeTruthy()
  })
})
