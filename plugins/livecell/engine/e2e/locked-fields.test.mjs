import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, computed, launch, open, tokenColor, within } from './support.mjs'

// /components 上锁定的集合、文本与选择类字段：按 DOM 属性、计算样式与真实点击和按键核对锁定不可绕过、外观随状态区分。
const [LIGHT] = MODES
const PATH = '/components'
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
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

// 浏览器不认 checkbox、switch、select、radio、range 与 color 的 readonly：只读时渲染为 disabled 加 data-kxed-readonly，鼠标与键盘都改不了值，未勾选的方框取只读底而不是禁用色。
test('readonly checkbox, switch, select, radio, slider and color picker ignore clicks and keys', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const selectors = ['#frozen_agree', '#frozen_active', '#frozen_status', '#frozen_tier-0', '#frozen_tier-1', '#frozen_volume', '#frozen_color']
    const values = () =>
      page.evaluate(
        (all) =>
          all.map((selector) => {
            const control = document.querySelector(selector)
            return ['checkbox', 'radio'].includes(control.type) ? control.checked : control.value
          }),
        selectors,
      )
    const before = await values()
    assert.deepEqual(before, [true, true, 'open', true, false, '40', '#228be6'])
    for (const selector of selectors) {
      const control = page.locator(selector)
      assert.equal(await control.getAttribute('data-kxed-readonly'), 'true', `${selector} is rendered readonly`)
      const announced = selector.startsWith('#frozen_tier') || selector === '#frozen_color' ? null : 'true'
      assert.equal(await control.getAttribute('aria-readonly'), announced, `${selector} aria-readonly only where ARIA allows it`)
      const box = await control.boundingBox()
      await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
      await control.evaluate((element) => element.focus())
      for (const key of ['Space', 'ArrowDown', 'Enter']) await page.keyboard.press(key)
    }
    assert.deepEqual(await values(), before, 'no readonly choice control changed its value')
    for (const selector of ['#frozen_agree', '#frozen_active', '#frozen_tier-1', '#frozen_volume', '#frozen_color']) {
      assert.equal(await computed(page.locator(selector), 'cursor'), 'default', `${selector} does not look clickable`)
    }
    assert.equal(await computed(page.locator('#frozen_status'), 'opacity'), '1', 'the readonly select text is not dimmed like a disabled one')
    assert.equal(await computed(page.locator('#frozen_tier-1'), 'background-color'), await tokenColor(page, '--kxed-readonly'))
    assert.equal(await computed(page.locator('[data-livecell-field="frozen_status"] .kxed-input-wrap'), 'background-color'), await tokenColor(page, '--kxed-readonly'))
  })
})
