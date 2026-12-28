import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

const css = ['tokens', 'tokens-components', 'livecell', 'field-shell', 'input', 'codeeditor'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
const prism = readFileSync(ASSETS + 'vendor/prism.min.js', 'utf8')
const UNDO = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'
const REDO = process.platform === 'darwin' ? 'Meta+Shift+z' : 'Control+y'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const lines = (count) => Array.from({ length: count }, (_, index) => `row${index + 1} { top: 0 }`).join('\n')

// 与 sdui/fields/code_editor/render.rs 同结构：禁用时外壳不带 tabindex。
const editor = (value, { control = '', gutter = true, after = '' } = {}) =>
  `<div class="kxed-field"><div id="shell" class="kxed-code-editor-wrap" style="--kxed-editor-rows:12" ${control === 'disabled' ? '' : 'tabindex="-1"'} x-data="kxedCodeEditor({ tab: '  ' })">${gutter ? '<div class="kxed-code-editor-gutter" aria-hidden="true" x-ref="gutter"></div>' : ''}<pre class="kxed-code-editor-highlight" aria-hidden="true" tabindex="-1"><code class="language-css" x-ref="code">${value}</code></pre><textarea id="ed" class="kxed-input kxed-code-editor" wrap="off" x-on:input="paint()" x-on:keydown.tab="indent($event)" x-ref="input" ${control}>\n${value}</textarea></div>${after}</div>`

async function within(body, run) {
  const opened = await openPage(browser, `<button id="before">before</button><main style="width: 480px">${body}</main>`, {
    viewport: { width: 800, height: 700 },
    head: '<link rel="stylesheet" href="/ux.css">',
    application: '<script defer src="/prism.js"></script>',
    files: { '/ux.css': { type: 'text/css', body: css }, '/prism.js': { type: 'text/javascript', body: prism } },
  })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const caretTo = (page, offset) =>
  page.evaluate((at) => {
    const input = document.getElementById('ed')
    input.focus()
    input.setSelectionRange(at < 0 ? input.value.length : at, at < 0 ? input.value.length : at)
  }, offset)

// 一行在三层里的纵坐标：行号与代码量文字本身，textarea 量不到文字，按内边距与行高算。
const layers = (page, row) =>
  page.evaluate((line) => {
    const shell = document.getElementById('shell')
    const input = document.getElementById('ed')
    const textTop = (element) => {
      const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
      let left = line - 1
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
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
      gutter: textTop(shell.querySelector('.kxed-code-editor-gutter')),
      code: textTop(shell.querySelector('code')),
      input: input.getBoundingClientRect().top + parseFloat(style.paddingTop) + (line - 0.5) * lineHeight - input.scrollTop,
      top: view.top,
      bottom: view.bottom,
    }
  }, row)

const scroll = (page) =>
  page.evaluate(() => {
    const shell = document.getElementById('shell')
    const input = document.getElementById('ed')
    return { top: shell.scrollTop, inner: [input.scrollTop, input.scrollLeft], heights: Array.from(shell.children, (layer) => Math.round(layer.getBoundingClientRect().height)) }
  })

const caretRow = (page) =>
  page.evaluate(() => {
    const input = document.getElementById('ed')
    const rows = [input.selectionStart, input.selectionEnd].map((offset) => input.value.slice(0, offset).split('\n').length)
    return rows[0] === rows[1] ? rows[0] : rows
  })

// 光标的横坐标取代码层里同一位置的文字，与外壳左右内沿、行号列比较。
const edges = (page) =>
  page.evaluate(() => {
    const shell = document.getElementById('shell')
    const gutter = shell.querySelector('.kxed-code-editor-gutter').getBoundingClientRect()
    const walker = document.createTreeWalker(shell.querySelector('code'), NodeFilter.SHOW_TEXT)
    const range = document.createRange()
    let left = document.getElementById('ed').selectionStart
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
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
async function assertCaretClearsGutter(page) {
  await caretTo(page, 40)
  const { caret, gutterRight } = await edges(page)
  await page.evaluate((distance) => (document.getElementById('shell').scrollLeft += distance), caret - gutterRight - 3)
  await page.keyboard.press('ArrowLeft')
  await nextFrame(page)
  const near = await edges(page)
  assert.ok(near.caret >= near.gutterRight, JSON.stringify(near))
}

function assertAligned(at, message) {
  assert.ok(Math.abs(at.gutter - at.input) <= 1.5 && Math.abs(at.code - at.input) <= 1.5, `${message}: ${JSON.stringify(at)}`)
  assert.ok(at.input > at.top && at.input < at.bottom, `${message} is outside the visible area: ${JSON.stringify(at)}`)
}

test('line numbers, code and caret stay on the same line after scrolling a long file', async () => {
  await within(editor(lines(60)), async (page) => {
    assertAligned(await layers(page, 1), 'line 1')
    await page.hover('#ed', { position: { x: 200, y: 60 } })
    await page.mouse.wheel(0, 400)
    await page.waitForFunction(() => document.getElementById('shell').scrollTop === 400)
    assertAligned(await layers(page, 25), 'line 25 after the wheel')
    assert.deepEqual((await scroll(page)).inner, [0, 0])
    // 光标在视野外时输入，浏览器把外壳滚到光标所在行。
    await caretTo(page, -1)
    await page.keyboard.type(' x')
    await page.waitForFunction(() => document.getElementById('shell').scrollTop > 800)
    assertAligned(await layers(page, 60), 'line 60 after typing')
  })
})

// 不带行号：行号列自己会把末尾空行算进高度，掩盖高亮层少一行。
test('a trailing newline takes a line in both text layers', async () => {
  await within(editor(lines(20), { gutter: false }), async (page) => {
    await caretTo(page, -1)
    const before = await scroll(page)
    await page.keyboard.press('Enter')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => document.getElementById('shell').scrollTop > 0)
    const after = await scroll(page)
    assert.ok(after.heights[0] > before.heights[0] + 30, JSON.stringify([before, after]))
    assert.deepEqual(after.inner, [0, 0])
  })
})

test('a long line scrolls the shell sideways and the caret never hides behind the line numbers', async () => {
  await within(editor(`${'q'.repeat(150)}\nend`), async (page) => {
    await caretTo(page, 150)
    await page.keyboard.type('q')
    await page.waitForFunction(() => document.getElementById('shell').scrollLeft > 300)
    assert.deepEqual((await scroll(page)).inner, [0, 0])
    const far = await edges(page)
    assert.ok(Math.abs(far.gutterLeft - far.shell) < 1, JSON.stringify(far))
    await assertCaretClearsGutter(page)
  })
})

test('an editor painted while hidden still keeps the caret clear of the line numbers', async () => {
  await within(`<div id="tab" style="display: none">${editor(`${'q'.repeat(150)}\nend`)}</div>`, async (page) => {
    await page.evaluate(() => (document.getElementById('tab').style.display = ''))
    await assertCaretClearsGutter(page)
  })
})

// 粘贴前后行号都是两位数，行号列不变宽，横坐标才只反映滚动。
test('pasting a block larger than the editor brings the caret into view', async () => {
  await within(editor(lines(10)), async (page) => {
    await caretTo(page, -1)
    await page.keyboard.insertText(`\n${lines(40)}\n${'q'.repeat(200)}`)
    await nextFrame(page)
    assertAligned(await layers(page, 51), 'line 51 after the paste')
    const { caret, gutterRight, right } = await edges(page)
    assert.ok(caret >= gutterRight && caret <= right + 1, JSON.stringify([caret, gutterRight, right]))
    assert.deepEqual((await scroll(page)).inner, [0, 0])
  })
})

test('typing a long line in a table cell does not widen the column', async () => {
  await within(`<table><tbody><tr><td>${editor('a')}</td></tr></tbody></table>`, async (page) => {
    const width = () => page.evaluate(() => document.getElementById('shell').getBoundingClientRect().width)
    const before = await width()
    assert.ok(before > 150 && before < 300, `${before}`)
    await page.focus('#ed')
    await page.keyboard.insertText('w'.repeat(80))
    assert.equal(await width(), before)
  })
})

test('PageUp and PageDown move the caret and the shell by one visible page', async () => {
  await within(editor(lines(60)), async (page) => {
    await caretTo(page, 2)
    await page.keyboard.press('PageDown')
    assert.equal(await caretRow(page), 12)
    assertAligned(await layers(page, 12), 'line 12 after PageDown')
    assert.ok((await scroll(page)).top > 150)
    await page.keyboard.press('Shift+PageDown')
    assert.deepEqual(await caretRow(page), [12, 23])
    await page.keyboard.press('Shift+PageUp')
    await page.keyboard.press('Shift+PageUp')
    assert.deepEqual(await caretRow(page), [1, 12], 'the selection keeps its anchor when it flips over')
    for (let step = 0; step < 6; step += 1) await page.keyboard.press('PageDown')
    assert.equal(await caretRow(page), 60)
    assertAligned(await layers(page, 60), 'line 60 after the last page')
    // 滚轮把光标滚出视野之后翻页，光标行要回到视野里。
    await page.evaluate(() => (document.getElementById('shell').scrollTop = 0))
    await page.keyboard.press('PageUp')
    assert.equal(await caretRow(page), 49)
    assertAligned(await layers(page, 49), 'line 49 after scrolling away')
  })
})

test('paging from the end of a long line onto a shorter one keeps the caret in view', async () => {
  await within(editor(`${lines(20)}\n${'q'.repeat(200)}\n${lines(40)}`), async (page) => {
    await caretTo(page, lines(20).length + 201)
    await page.keyboard.type('q')
    await page.waitForFunction(() => document.getElementById('shell').scrollLeft > 800)
    await page.keyboard.press('PageDown')
    assert.equal(await caretRow(page), 32)
    const { caret, gutterRight, right } = await edges(page)
    assert.ok(caret >= gutterRight && caret <= right, JSON.stringify([caret, gutterRight, right]))
  })
})

test('the shell starts at the requested rows and is the part the user resizes', async () => {
  await within(editor(lines(3)), async (page) => {
    const box = () =>
      page.evaluate(() => {
        const { left, top, right, bottom, height } = document.getElementById('shell').getBoundingClientRect()
        return { left, top, right, bottom, height, lineHeight: parseFloat(getComputedStyle(document.getElementById('ed')).lineHeight) }
      })
    const start = await box()
    assert.ok(Math.abs(start.height - 12 * start.lineHeight) < 16, JSON.stringify(start))
    await page.mouse.move(start.right - 4, start.bottom - 4)
    await page.mouse.down()
    await page.mouse.move(start.right - 4, start.bottom + 96, { steps: 4 })
    await page.mouse.up()
    const { height } = await box()
    assert.ok(Math.abs(height - start.height - 100) <= 2, `${start.height} -> ${height}`)
    assert.deepEqual((await scroll(page)).heights, Array(3).fill(Math.round(height - 2)))
  })
})

test('the editor is one Tab stop and clicking the line numbers keeps it focused', async () => {
  await within(editor(lines(60)), async (page) => {
    const focused = () => page.evaluate(() => document.activeElement.id)
    await page.focus('#before')
    await page.keyboard.press('Tab')
    assert.equal(await focused(), 'ed')
    const { x, y } = await page.locator('#shell').boundingBox()
    await page.mouse.click(x + 8, y + 60)
    assert.equal(await focused(), 'ed')
  })
})

test('undo and redo keep the layers aligned', async () => {
  await within(editor(lines(8)), async (page) => {
    await caretTo(page, -1)
    const original = await page.inputValue('#ed')
    await page.keyboard.press('Tab')
    const indented = await page.inputValue('#ed')
    await page.keyboard.press(UNDO)
    assert.equal(await page.inputValue('#ed'), original)
    await page.keyboard.press(REDO)
    assert.equal(await page.inputValue('#ed'), indented)
    assert.equal(await page.textContent('#shell code'), indented)
    assertAligned(await layers(page, 8), 'line 8 after redo')
  })
})

test('a readonly editor still pages and a disabled one can be scrolled from the keyboard', async () => {
  await within(editor(lines(60), { control: 'readonly' }), async (page) => {
    await caretTo(page, 0)
    await page.keyboard.press('PageDown')
    assert.equal(await caretRow(page), 12)
    await page.keyboard.type('x')
    assert.equal(await page.inputValue('#ed'), lines(60))
  })
  await within(editor(lines(60), { control: 'disabled' }), async (page) => {
    assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('shell')).opacity), '0.6')
    await page.focus('#before')
    await page.keyboard.press('Tab')
    await page.keyboard.press('PageDown')
    await page.waitForFunction(() => document.getElementById('shell').scrollTop > 100)
    assertAligned(await layers(page, 14), 'line 14 of the disabled editor')
  })
})

test('an invalid field turns the border to the error colour, focused or not', async () => {
  const invalid = { after: '<p class="kxed-error">bad</p><i id="danger" style="color: var(--kxed-danger)"></i>' }
  await within(`<style>*, ::before, ::after { transition: none !important }</style>${editor('a', invalid)}`, async (page) => {
    const colours = () => page.evaluate(() => [getComputedStyle(document.getElementById('shell')).borderTopColor, getComputedStyle(document.getElementById('danger')).color])
    const [rest, danger] = await colours()
    assert.equal(rest, danger)
    await page.focus('#ed')
    assert.equal((await colours())[0], danger)
  })
})
