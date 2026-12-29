import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

const css = ['tokens', 'tokens-components', 'livecell', 'field-shell', 'input', 'codeeditor'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
const prism = readFileSync(ASSETS + 'vendor/prism.min.js', 'utf8')
const UNDO = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'
const REDO = process.platform === 'darwin' ? 'Meta+Shift+z' : 'Control+y'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const lines = (count: number) => Array.from({ length: count }, (_, index) => `row${index + 1} { top: 0 }`).join('\n')

// 与 sdui/fields/code_editor/render.rs 同结构：禁用时外壳不带 tabindex。
const editor = (value: string, { control = '', gutter = true, after = '' } = {}) =>
  `<div class="kxed-field"><div id="shell" class="kxed-code-editor-wrap" style="--kxed-editor-rows:12" ${control === 'disabled' ? '' : 'tabindex="-1"'} x-data="kxedCodeEditor({ tab: '  ' })">${gutter ? '<div class="kxed-code-editor-gutter" aria-hidden="true" x-ref="gutter"></div>' : ''}<pre class="kxed-code-editor-highlight" aria-hidden="true" tabindex="-1"><code class="language-css" x-ref="code">${value}</code></pre><textarea id="ed" class="kxed-input kxed-code-editor" wrap="off" x-on:input="paint()" x-on:keydown.tab="indent($event)" x-ref="input" ${control}>\n${value}</textarea></div>${after}</div>`

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, `<button id="before">before</button><main style="width: 480px">${body}</main>`, {
    viewport: { width: 800, height: 700 },
    head: '<link rel="stylesheet" href="/ux.css">',
    application: '<script defer src="/prism.js"></script>',
    files: { '/ux.css': { type: 'text/css', body: css }, '/prism.js': { type: 'text/javascript', body: prism } },
  })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const caretTo = (page: Page, offset: number) =>
  page.evaluate((at) => {
    const input = window.element<HTMLTextAreaElement>('#ed')
    input.focus()
    input.setSelectionRange(at < 0 ? input.value.length : at, at < 0 ? input.value.length : at)
  }, offset)

// 一行在三层里的纵坐标：行号与代码量文字本身，textarea 量不到文字，按内边距与行高算。
const layers = (page: Page, row: number) =>
  page.evaluate((line) => {
    const shell = window.element('#shell')
    const input = window.element<HTMLTextAreaElement>('#ed')
    const textTop = (element: Element) => {
      const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
      let left = line - 1
      for (let node = walker.nextNode(); node instanceof Text; node = walker.nextNode()) {
        for (let at = 0; at < node.length; at += 1) {
          if (left === 0 && node.data[at] !== '\n') {
            const range = document.createRange()
            range.setStart(node, at)
            range.setEnd(node, at + 1)
            const box = range.getBoundingClientRect()
            return (box.top + box.bottom) / 2
          }
          if (node.data[at] === '\n') left -= 1
        }
      }
      return null
    }
    const style = getComputedStyle(input)
    const lineHeight = parseFloat(style.lineHeight)
    const view = shell.getBoundingClientRect()
    return {
      gutter: textTop(window.element('.kxed-code-editor-gutter', shell)),
      code: textTop(window.element('code', shell)),
      input: input.getBoundingClientRect().top + parseFloat(style.paddingTop) + (line - 0.5) * lineHeight - input.scrollTop,
      top: view.top,
      bottom: view.bottom,
    }
  }, row)

const scroll = (page: Page) =>
  page.evaluate(() => {
    const shell = window.element('#shell')
    const input = window.element<HTMLTextAreaElement>('#ed')
    return { top: shell.scrollTop, inner: [input.scrollTop, input.scrollLeft], heights: Array.from(shell.children, (layer) => Math.round(layer.getBoundingClientRect().height)) }
  })

const caretRow = (page: Page) =>
  page.evaluate(() => {
    const input = window.element<HTMLTextAreaElement>('#ed')
    const rows = [input.selectionStart, input.selectionEnd].map((offset) => input.value.slice(0, offset).split('\n').length)
    return rows[0] === rows[1] ? rows[0] : rows
  })

// 光标的横坐标取代码层里同一位置的文字，与外壳左右内沿、行号列比较。
const edges = (page: Page) =>
  page.evaluate(() => {
    const shell = window.element('#shell')
    const gutter = window.element('.kxed-code-editor-gutter', shell).getBoundingClientRect()
    const walker = document.createTreeWalker(window.element('code', shell), NodeFilter.SHOW_TEXT)
    const range = document.createRange()
    let left = window.element<HTMLTextAreaElement>('#ed').selectionStart
    for (let node = walker.nextNode(); node instanceof Text; node = walker.nextNode()) {
      if (left <= node.length) {
        range.setStart(node, left)
        break
      }
      left -= node.length
    }
    const inner = shell.getBoundingClientRect().left + 1
    return { shell: inner, right: inner + shell.clientWidth, gutterLeft: gutter.left, gutterRight: gutter.right, caret: range.getBoundingClientRect().left }
  })

// 光标停在紧挨行号的位置，再左移一格就会进到行号下面。
async function expectCaretClearsGutter(page: Page) {
  await caretTo(page, 40)
  const { caret, gutterRight } = await edges(page)
  await page.evaluate((distance) => (window.element('#shell').scrollLeft += distance), caret - gutterRight - 3)
  await page.keyboard.press('ArrowLeft')
  await nextFrame(page)
  const near = await edges(page)
  expect(near.caret >= near.gutterRight, JSON.stringify(near)).toBeTruthy()
}

function expectAligned(at: Awaited<ReturnType<typeof layers>>, message: string) {
  expect(Math.abs(defined(at.gutter, '行号纵坐标') - at.input) <= 1.5 && Math.abs(defined(at.code, '代码纵坐标') - at.input) <= 1.5, `${message}: ${JSON.stringify(at)}`).toBeTruthy()
  expect(at.input > at.top && at.input < at.bottom, `${message}落在可见区域之外：${JSON.stringify(at)}`).toBeTruthy()
}

it('长文件滚动后行号、代码与光标仍在同一行', async () => {
  await within(editor(lines(60)), async (page) => {
    expectAligned(await layers(page, 1), '第 1 行')
    await page.hover('#ed', { position: { x: 200, y: 60 } })
    await page.mouse.wheel(0, 400)
    await page.waitForFunction(() => window.element('#shell').scrollTop === 400)
    expectAligned(await layers(page, 25), '滚轮之后的第 25 行')
    expect((await scroll(page)).inner).toStrictEqual([0, 0])
    // 光标在视野外时输入，浏览器把外壳滚到光标所在行。
    await caretTo(page, -1)
    await page.keyboard.type(' x')
    await page.waitForFunction(() => window.element('#shell').scrollTop > 800)
    expectAligned(await layers(page, 60), '输入之后的第 60 行')
  })
})

// 不带行号：行号列自己会把末尾空行算进高度，掩盖高亮层少一行。
it('末尾换行在两个文字层里都占一行', async () => {
  await within(editor(lines(20), { gutter: false }), async (page) => {
    await caretTo(page, -1)
    const before = await scroll(page)
    await page.keyboard.press('Enter')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => window.element('#shell').scrollTop > 0)
    const after = await scroll(page)
    expect(after.heights[0] > before.heights[0] + 30, JSON.stringify([before, after])).toBeTruthy()
    expect(after.inner).toStrictEqual([0, 0])
  })
})

it('长行让外壳横向滚动，光标不会藏到行号下面', async () => {
  await within(editor(`${'q'.repeat(150)}\nend`), async (page) => {
    await caretTo(page, 150)
    await page.keyboard.type('q')
    await page.waitForFunction(() => window.element('#shell').scrollLeft > 300)
    expect((await scroll(page)).inner).toStrictEqual([0, 0])
    const far = await edges(page)
    expect(Math.abs(far.gutterLeft - far.shell) < 1, JSON.stringify(far)).toBeTruthy()
    await expectCaretClearsGutter(page)
  })
})

it('隐藏状态下绘制的编辑器显示后，光标仍不被行号挡住', async () => {
  await within(`<div id="tab" style="display: none">${editor(`${'q'.repeat(150)}\nend`)}</div>`, async (page) => {
    await page.evaluate(() => (window.element('#tab').style.display = ''))
    await expectCaretClearsGutter(page)
  })
})

// 粘贴前后行号都是两位数，行号列不变宽，横坐标才只反映滚动。
it('粘贴超过编辑器大小的内容后光标进入视野', async () => {
  await within(editor(lines(10)), async (page) => {
    await caretTo(page, -1)
    await page.keyboard.insertText(`\n${lines(40)}\n${'q'.repeat(200)}`)
    await nextFrame(page)
    expectAligned(await layers(page, 51), '粘贴之后的第 51 行')
    const { caret, gutterRight, right } = await edges(page)
    expect(caret >= gutterRight && caret <= right + 1, JSON.stringify([caret, gutterRight, right])).toBeTruthy()
    expect((await scroll(page)).inner).toStrictEqual([0, 0])
  })
})

it('在表格单元格里输入长行不撑宽列', async () => {
  await within(`<table><tbody><tr><td>${editor('a')}</td></tr></tbody></table>`, async (page) => {
    const width = () => page.evaluate(() => window.element('#shell').getBoundingClientRect().width)
    const before = await width()
    expect(before > 150 && before < 300, `${before}`).toBeTruthy()
    await page.focus('#ed')
    await page.keyboard.insertText('w'.repeat(80))
    expect(await width()).toBe(before)
  })
})

it('PageUp 与 PageDown 让光标和外壳移动一个可见页', async () => {
  await within(editor(lines(60)), async (page) => {
    await caretTo(page, 2)
    await page.keyboard.press('PageDown')
    expect(await caretRow(page)).toBe(12)
    expectAligned(await layers(page, 12), 'PageDown 之后的第 12 行')
    expect((await scroll(page)).top > 150).toBeTruthy()
    await page.keyboard.press('Shift+PageDown')
    expect(await caretRow(page)).toStrictEqual([12, 23])
    await page.keyboard.press('Shift+PageUp')
    await page.keyboard.press('Shift+PageUp')
    expect(await caretRow(page), '选区翻转方向时锚点不动').toStrictEqual([1, 12])
    for (let step = 0; step < 6; step += 1) await page.keyboard.press('PageDown')
    expect(await caretRow(page)).toBe(60)
    expectAligned(await layers(page, 60), '翻到最后一页后的第 60 行')
    // 滚轮把光标滚出视野之后翻页，光标行要回到视野里。
    await page.evaluate(() => (window.element('#shell').scrollTop = 0))
    await page.keyboard.press('PageUp')
    expect(await caretRow(page)).toBe(49)
    expectAligned(await layers(page, 49), '滚出视野再翻页后的第 49 行')
  })
})

it('从长行末尾翻页到较短的行时光标保持在视野内', async () => {
  await within(editor(`${lines(20)}\n${'q'.repeat(200)}\n${lines(40)}`), async (page) => {
    await caretTo(page, lines(20).length + 201)
    await page.keyboard.type('q')
    await page.waitForFunction(() => window.element('#shell').scrollLeft > 800)
    await page.keyboard.press('PageDown')
    expect(await caretRow(page)).toBe(32)
    const { caret, gutterRight, right } = await edges(page)
    expect(caret >= gutterRight && caret <= right, JSON.stringify([caret, gutterRight, right])).toBeTruthy()
  })
})

it('外壳初始高度按请求的行数，用户拖拽调整的也是外壳', async () => {
  await within(editor(lines(3)), async (page) => {
    const box = () =>
      page.evaluate(() => {
        const { left, top, right, bottom, height } = window.element('#shell').getBoundingClientRect()
        return { left, top, right, bottom, height, lineHeight: parseFloat(getComputedStyle(window.element('#ed')).lineHeight) }
      })
    const start = await box()
    expect(Math.abs(start.height - 12 * start.lineHeight) < 16, JSON.stringify(start)).toBeTruthy()
    await page.mouse.move(start.right - 4, start.bottom - 4)
    await page.mouse.down()
    await page.mouse.move(start.right - 4, start.bottom + 96, { steps: 4 })
    await page.mouse.up()
    const { height } = await box()
    expect(Math.abs(height - start.height - 100) <= 2, `${start.height} -> ${height}`).toBeTruthy()
    expect((await scroll(page)).heights).toStrictEqual(Array(3).fill(Math.round(height - 2)))
  })
})

it('编辑器只占一个 Tab 停靠点，点击行号后仍保持聚焦', async () => {
  await within(editor(lines(60)), async (page) => {
    const focused = () => page.evaluate(() => window.defined(document.activeElement).id)
    await page.focus('#before')
    await page.keyboard.press('Tab')
    expect(await focused()).toBe('ed')
    const { x, y } = defined(await page.locator('#shell').boundingBox(), '外壳的位置')
    await page.mouse.click(x + 8, y + 60)
    expect(await focused()).toBe('ed')
  })
})

const countEscapes = (page: Page) => page.evaluate(() => window.addEventListener('keydown', (event) => event.key === 'Escape' && (document.body.dataset.escapes = `${document.body.dataset.escapes ?? ''}x`)))
const escapes = (page: Page) => page.evaluate(() => (document.body.dataset.escapes ?? '').length)
const hasFocus = (page: Page, role: 'button' | 'textbox', name?: string) => page.getByRole(role, { name }).evaluate((element) => element === document.activeElement)

it('第一次 Esc 不冒泡，之后的 Shift+Tab 离开编辑器，第二次 Esc 交给外层', async () => {
  await within(editor('  a'), async (page) => {
    await countEscapes(page)
    await caretTo(page, 3)
    await page.keyboard.press('Escape')
    expect(await escapes(page)).toBe(0)
    await page.keyboard.press('Shift+Tab')
    expect(await hasFocus(page, 'button', 'before')).toBe(true)
    expect(await page.inputValue('#ed')).toBe('  a')

    await caretTo(page, 3)
    await page.keyboard.press('Escape')
    expect(await escapes(page)).toBe(0)
    await page.keyboard.press('Escape')
    expect(await escapes(page)).toBe(1)
  })
})

it('只读编辑器不拦 Tab，Esc 直接交给外层', async () => {
  await within(editor('a', { control: 'readonly', after: '<button>after</button>' }), async (page) => {
    await countEscapes(page)
    await caretTo(page, 0)
    await page.keyboard.press('Tab')
    expect(await hasFocus(page, 'button', 'after')).toBe(true)
    expect(await page.inputValue('#ed')).toBe('a')
    await caretTo(page, 0)
    await page.keyboard.press('Escape')
    expect(await escapes(page)).toBe(1)
  })
})

it('撤销与重做后各层仍对齐', async () => {
  await within(editor(lines(8)), async (page) => {
    await caretTo(page, -1)
    const original = await page.inputValue('#ed')
    await page.keyboard.press('Tab')
    const indented = await page.inputValue('#ed')
    await page.keyboard.press(UNDO)
    expect(await page.inputValue('#ed')).toBe(original)
    await page.keyboard.press(REDO)
    expect(await page.inputValue('#ed')).toBe(indented)
    expect(await page.textContent('#shell code')).toBe(indented)
    expectAligned(await layers(page, 8), '重做之后的第 8 行')
  })
})

it('只读编辑器仍可翻页，禁用的编辑器可以用键盘滚动', async () => {
  await within(editor(lines(60), { control: 'readonly' }), async (page) => {
    await caretTo(page, 0)
    await page.keyboard.press('PageDown')
    expect(await caretRow(page)).toBe(12)
    await page.keyboard.type('x')
    expect(await page.inputValue('#ed')).toBe(lines(60))
  })
  await within(editor(lines(60), { control: 'disabled' }), async (page) => {
    expect(await page.evaluate(() => getComputedStyle(window.element('#shell')).opacity)).toBe('0.6')
    await page.focus('#before')
    await page.keyboard.press('Tab')
    await page.keyboard.press('PageDown')
    await page.waitForFunction(() => window.element('#shell').scrollTop > 100)
    expectAligned(await layers(page, 14), '禁用编辑器的第 14 行')
  })
})

it('字段校验不通过时边框为错误色，聚焦与否都一样', async () => {
  const invalid = { after: '<p class="kxed-error">bad</p><i id="danger" style="color: var(--kxed-danger)"></i>' }
  await within(`<style>*, ::before, ::after { transition: none !important }</style>${editor('a', invalid)}`, async (page) => {
    const colours = () => page.evaluate(() => [getComputedStyle(window.element('#shell')).borderTopColor, getComputedStyle(window.element('#danger')).color])
    const [rest, danger] = await colours()
    expect(rest).toBe(danger)
    await page.focus('#ed')
    expect((await colours())[0]).toBe(danger)
  })
})
