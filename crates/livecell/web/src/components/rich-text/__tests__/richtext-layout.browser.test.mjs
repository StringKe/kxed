import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from '#tests/real-browser'
import { field, formPage, toHtml, toolButton, toRich, within } from './richtext-page.mjs'

let browser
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
const panel = (html) => `<div data-panel hidden>${html}</div>`
// 编辑器建好后还有延后的尺寸计算；用户切到这一页要晚得多，等它们在隐藏状态下跑完再显示。
async function reveal(page) {
  await page.waitForTimeout(500)
  await page.evaluate(() => void (document.querySelector('[data-panel]').hidden = false))
}
const conceal = (page) => page.evaluate(() => void (document.querySelector('[data-panel]').hidden = true))
const theme = (page, value) => page.evaluate((next) => document.documentElement.setAttribute('data-kxed-theme', next), value)
const form = (config = {}, value = VALUE) => formPage(panel(field('body', { value, config })))

// 工具栏、编辑区与状态栏首尾相接占满容器，正在用的编辑面占满编辑区；返回各部分的高度。
function geometry(page) {
  return page.evaluate(() => {
    const container = document.querySelector('.jodit-container')
    const box = (selector) => {
      const element = container.querySelector(selector)
      return element?.getClientRects().length ? element.getBoundingClientRect() : null
    }
    const outer = container.getBoundingClientRect()
    const toolbar = box('.jodit-toolbar__box')
    const workplace = box('.jodit-workplace')
    const status = box('.jodit-status-bar')
    const surface = box('.ace_editor') ?? box('textarea.jodit-source__mirror') ?? box('iframe.jodit-wysiwyg_iframe')
    const gaps = {
      aboveWorkplace: workplace.top - (toolbar?.bottom ?? outer.top),
      belowWorkplace: (status?.top ?? outer.bottom) - workplace.bottom,
      belowStatus: outer.bottom - (status?.bottom ?? outer.bottom),
      surface: workplace.height - surface.height,
    }
    return { gaps, height: outer.height, toolbar: toolbar?.height ?? 0, workplace: workplace.height, status: status?.height ?? 0 }
  })
}

async function filled(page, label) {
  const off = (result) => Object.values(result.gaps).some((gap) => Math.abs(gap) > 1.5)
  const deadline = Date.now() + 3_000
  let result = await geometry(page)
  while (off(result) && Date.now() < deadline) {
    await page.waitForTimeout(50)
    result = await geometry(page)
  }
  assert.ok(!off(result), `${label}: ${JSON.stringify(result)}`)
  return result
}

test('a field built inside a hidden panel fills its height once shown, in both modes', async () => {
  await within(browser, form(), async (page) => {
    await reveal(page)
    const rich = await filled(page, 'rich')
    assert.equal(rich.height, 480)
    await toHtml(page)
    assert.equal((await filled(page, 'html')).height, 480)
    await conceal(page)
    // 藏着的时候窗口尺寸变化会让编辑器按零高重算一次。
    await page.setViewportSize({ width: 700, height: 800 })
    await page.waitForTimeout(400)
    await reveal(page)
    await filled(page, 'html after a hidden resize')
    await toRich(page)
    await filled(page, 'back to rich')
  })
})

test('a short editor built hidden keeps its editing area inside the set height', async () => {
  await within(browser, form({ options: { height: 260 } }, LONG), async (page) => {
    await reveal(page)
    assert.equal((await filled(page, 'rich')).height, 260)
    await toHtml(page)
    assert.equal((await filled(page, 'html')).height, 260)
  })
})

// 同一份配置的两个字段，一个建好时可见，一个建好时藏着。
for (const height of ['auto', 220]) {
  test(`height ${height}: a field built hidden ends up the same size as one built visible`, async () => {
    const config = { options: { height } }
    await within(browser, formPage(field('first', { value: VALUE, config }) + panel(field('body', { value: VALUE, config }))), async (page) => {
      await reveal(page)
      const sizes = () =>
        page.evaluate(() =>
          Array.from(document.querySelectorAll('.jodit-container'), (container) => {
            const frame = container.querySelector('iframe')
            return [container.offsetHeight, frame.offsetHeight, frame.contentDocument.documentElement.scrollHeight]
          }),
        )
      await page.waitForTimeout(600)
      const [visible, built] = await sizes()
      assert.deepEqual(built, visible)
      assert.equal(built[2], built[1], 'the empty editing area must not scroll')
    })
  })
}

test('height auto built hidden grows with the content and leaves no gap', async () => {
  await within(browser, form({ options: { height: 'auto' } }), async (page) => {
    await reveal(page)
    const short = await filled(page, 'short')
    assert.ok(short.height >= 200 && short.height < 320, `short content: ${short.height}`)
    await page.frameLocator('iframe.jodit-wysiwyg_iframe').locator('p').click()
    await page.keyboard.press('End')
    for (let line = 0; line < 20; line += 1) await page.keyboard.press('Enter')
    await page.waitForFunction(() => document.querySelector('.jodit-container').offsetHeight > 500)
    await filled(page, 'long')
    await toHtml(page)
    await filled(page, 'html')
  })
})

test('height auto with a maximum stops there and scrolls inside the editing area', async () => {
  await within(browser, form({ options: { height: 'auto', maxHeight: 320 } }, LONG), async (page) => {
    await reveal(page)
    await page.waitForFunction(() => document.querySelector('.jodit-container').offsetHeight === 320)
    await filled(page, 'rich')
    await toHtml(page)
    assert.ok((await geometry(page)).height <= 320)
  })
})

test('the resize handle, a hidden status bar, no toolbar and full screen keep the editor filled', async () => {
  await within(browser, form({ tools: ['bold', 'fullsize'] }), async (page) => {
    await reveal(page)
    await filled(page, 'shown')
    const handle = await page.locator('.jodit-editor__resize svg').boundingBox()
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
    await page.mouse.down()
    await page.mouse.move(handle.x + handle.width / 2, handle.y + 120, { steps: 4 })
    await page.mouse.up()
    const dragged = await filled(page, 'dragged')
    assert.ok(dragged.height > 560, `dragged height: ${dragged.height}`)
    await toolButton(page, 'fullsize').click()
    const full = await filled(page, 'full screen')
    assert.equal(full.height, page.viewportSize().height)
    await toolButton(page, 'fullsize').click()
    assert.equal((await filled(page, 'restored')).height, dragged.height)
  })
  await within(browser, form({ tools: [], options: { statusbar: false, allowResizeY: false } }), async (page) => {
    await reveal(page)
    const bare = await filled(page, 'bare')
    assert.deepEqual([bare.toolbar, bare.status, bare.workplace], [0, 0, 480])
  })
})

// 可见的编辑器界面里：暗色主题下不能有浅色底，两种主题下文字与图标都要和底色分得开。
function unreadable(page, dark) {
  return page.evaluate((isDark) => {
    const context = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true })
    const rgba = (color) => {
      context.clearRect(0, 0, 1, 1)
      context.fillStyle = color
      context.fillRect(0, 0, 1, 1)
      return Array.from(context.getImageData(0, 0, 1, 1).data)
    }
    const over = (top, bottom) => top.slice(0, 3).map((channel, index) => (channel * top[3] + bottom[index] * (255 - top[3])) / 255)
    const luminance = (color) => {
      const [r, g, b] = color.map((channel) => (channel / 255 <= 0.03928 ? channel / 255 / 12.92 : ((channel / 255 + 0.055) / 1.055) ** 2.4))
      return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    const background = (element) => {
      const layers = []
      for (let node = element; node; node = node.parentElement) {
        const color = rgba(getComputedStyle(node).backgroundColor)
        if (color[3]) layers.push(color)
        if (color[3] === 255) break
      }
      return layers.reduceRight((below, layer) => over(layer, below), rgba(getComputedStyle(document.body).getPropertyValue('--kxed-surface')).slice(0, 3))
    }
    const name = (element) =>
      `${element.tagName.toLowerCase()}.${String(element.className?.baseVal ?? element.className)
        .split(' ')
        .slice(0, 2)
        .join('.')}`
    const found = new Set()
    for (const element of document.querySelectorAll('.jodit-container, .jodit-container *, .jodit-box, .jodit-box *, .jodit-dialog, .jodit-dialog *')) {
      const style = getComputedStyle(element)
      if (!element.getClientRects().length || style.visibility === 'hidden' || element.closest('[disabled], .jodit-color-picker__color-item, .jodit-dialog__overlay, .jodit-ui-tooltip-container')) continue
      const fill = rgba(style.backgroundColor)
      if (isDark && fill[3] > 128 && luminance(fill.slice(0, 3)) > 0.4 && !element.matches('.ace_cursor, .jodit-ui-checkbox__switch-slider, .jodit-ui-checkbox__switch-slider *')) found.add(`light background on ${name(element)} ${style.backgroundColor}`)
      const text = Array.from(element.childNodes).some((node) => node.nodeType === 3 && node.textContent.trim())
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

const closePopups = async (page) => {
  await page.locator('#body-label').click()
  await page.locator('.jodit-popup').waitFor({ state: 'detached' })
}

for (const mode of ['light', 'dark']) {
  const dark = mode === 'dark'

  test(`${mode} theme: the editor shell takes the theme surface and leaves no corner or gap of its own`, async () => {
    await within(browser, form(), async (page) => {
      await theme(page, mode)
      await reveal(page)
      const shell = await page.evaluate(() => {
        const style = (selector) => getComputedStyle(document.querySelector(selector))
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
      assert.deepEqual(shell.fills, [shell.surface, shell.surface, shell.surface])
      assert.deepEqual(shell.radii, ['0px', '0px', '0px'])
    })
  })

  test(`${mode} theme: toolbar, popups, dialog and code box stay readable`, async () => {
    const tools = ['heading2', 'bold', 'textColor', 'link', 'image', 'table', 'undo']
    await within(browser, form({ tools, options: { sourceEditorNativeOptions: { showGutter: true } } }, CODE), async (page) => {
      await theme(page, mode)
      await reveal(page)
      await filled(page, mode)
      const audit = async (label) => assert.deepEqual(await unreadable(page, dark), [], label)
      await audit('toolbar')
      for (const tool of ['paragraph', 'brush', 'link', 'image', 'table']) {
        await toolButton(page, tool).click()
        await page.locator('.jodit-popup').waitFor()
        if (tool === 'table') await page.locator('.jodit-form__table-creator-box span').nth(12).hover()
        await audit(tool)
        await closePopups(page)
      }
      await page.evaluate(() => void Object.values(window.Jodit.instances)[0].confirm('message', 'title', () => {}))
      await page.locator('.jodit-dialog__panel').waitFor()
      await audit('dialog')
      await page.keyboard.press('Escape')
      const content = page.frameLocator('iframe.jodit-wysiwyg_iframe')
      await content.locator('td').click()
      await page.locator('.jodit-popup').waitFor()
      await audit('table cell')
      await closePopups(page)
      await content.locator('img').dblclick()
      await page.locator('.jodit-dialog__panel:visible').waitFor()
      await audit('image properties')
      await page.locator('.jodit-dialog__panel:visible').getByText('Advanced', { exact: true }).click()
      const locked = await page.evaluate(() => [...document.querySelectorAll('.jodit-dialog input[disabled]')].filter((input) => input.offsetWidth).map((input) => getComputedStyle(input).backgroundColor))
      assert.ok(locked.length > 0 && locked.every((color) => color !== 'rgb(240, 240, 240)'), JSON.stringify(locked))
      await page.keyboard.press('Escape')
      await content.locator('.card').click()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.jodit-ui-search input').first().waitFor()
      await audit('search')
      await page.keyboard.press('Escape')
      await page.evaluate(() => {
        const { message } = Object.values(window.Jodit.instances)[0]
        message.info('info')
        message.error('error')
        message.success('success')
      })
      await page.locator('.jodit-ui-message').nth(2).waitFor()
      await audit('messages')
      await toHtml(page)
      await page.locator('.ace_line .ace_comment').first().waitFor()
      await audit('code box')
      await page.locator('.ace_editor textarea').focus()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.ace_search').waitFor()
      await audit('code search')
    })
  })
}

test('the placeholder starts where the phone width text starts', async () => {
  await within(browser, formPage(field('body', { value: '' })), async (page) => {
    const placeholder = page.locator('.jodit-placeholder')
    await placeholder.waitFor()
    const [text, frame] = await Promise.all([placeholder.boundingBox(), page.locator('iframe.jodit-wysiwyg_iframe').boundingBox()])
    assert.ok(text.x >= frame.x && text.x + text.width <= frame.x + frame.width + 1, JSON.stringify({ text, frame }))
  })
})

test('the stuck toolbar sits below the panel top bar and at the edge inside a dialog', async () => {
  const editor = field('body', { value: LONG, config: { options: { height: 1500 } } })
  for (const [wrap, expected] of [
    [(html) => `<div class="kxed-panel">${html}</div>`, 56],
    [(html) => `<div class="kxed-panel"><div role="dialog">${html}</div></div>`, 0],
  ]) {
    await within(browser, formPage(wrap(editor)), async (page) => {
      await page.evaluate(() => window.scrollTo(0, 400))
      await page.locator('.jodit_sticky').waitFor()
      const top = await page.evaluate(() => document.querySelector('.jodit-toolbar__box').getBoundingClientRect().top)
      assert.ok(Math.abs(top - expected) < 2, String(top))
    })
  }
})

test('a long image name leaves the image list and its buttons inside a narrow field', async () => {
  const editor = field('body', { value: `<p><img src="/media/${'a'.repeat(120)}"></p>` })
  await within(browser, formPage(`<div style="width: 300px">${editor}</div>`), async (page) => {
    await page.locator('.kxed-richtext-image').waitFor()
    const size = await page.evaluate(() => {
      const list = document.querySelector('.kxed-richtext-images')
      const right = Math.max(...Array.from(list.querySelectorAll('button'), (button) => button.getBoundingClientRect().right))
      return { scroll: list.scrollWidth, client: list.clientWidth, right, edge: list.getBoundingClientRect().right }
    })
    assert.ok(size.scroll <= size.client && size.right <= size.edge, JSON.stringify(size))
  })
})
