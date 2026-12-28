import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { buffer } from 'node:stream/consumers'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { WEB } from '#tests/paths'
import { MODES, computed, launch, open, tokenColor, within } from './support.mjs'

// /components 上锁定的集合、文本与选择类字段：按 DOM 属性、计算样式与真实点击和按键核对锁定不可绕过、外观随状态区分。
const [LIGHT, DARK] = MODES
const PATH = '/components'
let browser

// 元素上的颜色类自定义属性按当前配色解析成计算色，与 tokenColor 的结果同一种写法。
const resolvedColor = (locator, property) =>
  locator.evaluate((element, name) => {
    const probe = document.body.appendChild(document.createElement('span'))
    probe.style.color = getComputedStyle(element).getPropertyValue(name)
    const color = getComputedStyle(probe).color
    probe.remove()
    return color
  }, property)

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
    const [download] = await Promise.all([page.waitForEvent('download'), file.locator('a[download]').click()])
    assert.equal(download.suggestedFilename(), 'contract.pdf')
    const expected = readFileSync(WEB + '../../../examples/livecell-foundation/assets/contract.pdf')
    assert.deepEqual(await buffer(await download.createReadStream()), expected)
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
      return { action: size('[data-livecell-field="contacts_lg"] .kxed-repeater-actions button'), reveal: size('[data-livecell-field="secret_lg"] .kxed-affix .kxed-reveal-toggle'), input: size('[data-livecell-field="secret_lg"] .kxed-input') }
    })
    assert.equal(large.action.font, large.input.font, 'repeater buttons take the large font size')
    assert.equal(large.reveal.font, large.input.font, 'the reveal key takes the large font size')
    // 档位已改名：md 字段的条目图标键比字段高一档为 34px（默认 sm 字段为 28px），密码显示键取 md 的 28px（sm 为 26px）。
    assert.ok(large.action.height > 28 && large.reveal.height > 26, `inline buttons grow with the lg field: ${JSON.stringify(large)}`)
  })
})

// 只读的 TextInput、MarkdownEditor 与 RichText 照 Mantine 与可编辑同底（只隐藏插入光标），禁用的三者同取 --kxed-disabled 底；编辑器的工具栏按钮两种都不可点。
test('readonly and disabled text, markdown and rich text fields share one locked look per state', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const background = (name, shell) => computed(page.locator(`[data-livecell-field="${name}"] ${shell}`), 'background-color')
    const readonly = await tokenColor(page, '--kxed-surface')
    const disabled = await tokenColor(page, '--kxed-disabled')
    assert.notEqual(readonly, disabled, 'disabled differs from an editable shell')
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
    for (const name of ['frozen_notes', 'archived_notes']) {
      const buttons = page.locator(`[data-livecell-field="${name}"] .kxed-markdown-toolbar button`)
      assert.ok((await buttons.count()) > 0, `${name} renders its toolbar`)
      assert.equal(await buttons.evaluateAll((all) => all.every((button) => button.disabled && getComputedStyle(button).cursor === 'not-allowed')), true, `${name} toolbar buttons are locked`)
    }
    // 全选、全屏与打印不改内容，只读时 Jodit 让它们可用，这里只看会改内容的按钮。
    for (const name of ['frozen_body', 'archived_body']) {
      for (const tool of ['bold', 'link', 'undo', 'redo']) {
        // 工具栏建好后，Jodit 过一小会儿才把按钮状态刷成锁定。
        const locked = page.locator(`[data-livecell-field="${name}"] .jodit-toolbar-button_${tool} button:disabled`).first()
        await locked.waitFor({ timeout: 4_000 }).catch(() => assert.fail(`${name} ${tool} is locked`))
      }
    }
    assert.equal(await page.locator('#frozen_code').evaluate((input) => input.readOnly && !input.disabled), true)
  })
})

// 选择类与自定义取色/滑块/下拉控件在只读态下拦截鼠标与键盘修改，保持原值与只读外观而不呈现禁用色。
test('readonly checkbox, switch, select, radio, slider and color picker ignore clicks and keys', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const valueSelectors = ['#frozen_agree', '#frozen_active', '#frozen_status', '#frozen_tier-0', '#frozen_tier-1', '#frozen_volume', '#frozen_color']
    const values = () =>
      page.evaluate(
        (all) =>
          all.map((selector) => {
            const control = document.querySelector(selector)
            return ['checkbox', 'radio'].includes(control.type) ? control.checked : control.value
          }),
        valueSelectors,
      )
    const before = await values()
    assert.deepEqual(before, [true, true, 'open', true, false, '40', '#228be6'])
    const interactiveTargets = [
      ['#frozen_agree', 'true', 'true'],
      ['#frozen_active', 'true', 'true'],
      ['[data-livecell-field="frozen_status"] .kxed-select-trigger', 'true', 'true'],
      ['#frozen_tier-0', 'true', null],
      ['#frozen_tier-1', 'true', null],
      ['[data-livecell-field="frozen_volume"] .kxed-slider-thumb', 'true', 'true'],
      ['[data-livecell-field="frozen_color"] .kxed-color-swatch-trigger', null, null],
    ]
    for (const [selector, readonlyMarker, announced] of interactiveTargets) {
      const control = page.locator(selector)
      if (readonlyMarker) assert.equal(await control.getAttribute('data-kxed-readonly'), readonlyMarker, `${selector} is rendered readonly`)
      if (readonlyMarker) assert.equal(await control.getAttribute('aria-readonly'), announced, `${selector} aria-readonly only where ARIA allows it`)
      const box = await control.boundingBox()
      await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
      await control.evaluate((element) => element.focus())
      for (const key of ['Space', 'ArrowDown', 'Enter']) await page.keyboard.press(key)
    }
    assert.equal(await page.locator('#frozen_color').evaluate((input) => input.readOnly && !input.disabled), true)
    assert.deepEqual(await values(), before, 'no readonly choice control changed its value')
    for (const selector of ['#frozen_agree', '#frozen_active', '#frozen_tier-1', '[data-livecell-field="frozen_status"] .kxed-select-trigger', '[data-livecell-field="frozen_volume"] .kxed-slider-thumb', '[data-livecell-field="frozen_color"] .kxed-color-swatch-trigger']) {
      assert.equal(await computed(page.locator(selector), 'cursor'), 'default', `${selector} does not look clickable`)
    }
    assert.equal(await computed(page.locator('[data-livecell-field="frozen_status"] .kxed-select-trigger'), 'opacity'), '1', 'the readonly select text is not dimmed like a disabled one')
    assert.equal(await computed(page.locator('#frozen_tier-1'), 'background-color'), await tokenColor(page, '--kxed-readonly'))
    // 选择器触发器与取色输入框的只读底照 Mantine 与可编辑相同。
    assert.equal(await computed(page.locator('[data-livecell-field="frozen_status"] .kxed-select-trigger'), 'background-color'), await tokenColor(page, '--kxed-surface'))
    assert.equal(await computed(page.locator('[data-livecell-field="frozen_color"] .kxed-input-wrap'), 'background-color'), await tokenColor(page, '--kxed-surface'))
  })
})

// 只读的关闭 Switch、Slider 底轨与 SegmentedControl 底槽取 --kxed-readonly，开启的轨道与选中指示块保留；两种配色下只读底都不同于禁用底、页面底色与可编辑的关闭轨道和底轨。
// SegmentedControl 只读只换光标不换底，亮色下只读底槽与可编辑底槽同为 gray-1，所以底槽不比可编辑；只读底与 subtle 同档，也不比。
// 暗色下 Switch 关闭轨道照 Mantine 取 dark-5，与 --kxed-readonly 同值，所以暗色的关闭轨道也不比可编辑。
test('readonly switch, slider and segmented control take the readonly fill and keep their selected state', async () => {
  for (const mode of [LIGHT, DARK]) {
    await within(await open(browser, PATH, mode), async (page) => {
      const readonly = await tokenColor(page, '--kxed-readonly')
      const root = page.locator('[data-livecell-field="frozen_view"] div.kxed-segmented')
      assert.equal(await computed(page.locator('#frozen_muted'), 'background-color'), readonly, `${mode.name}: the off readonly switch track`)
      assert.equal(await computed(page.locator('#frozen_active'), 'background-color'), await tokenColor(page, '--kxed-primary'), `${mode.name}: the on readonly switch keeps the primary track`)
      assert.equal(await resolvedColor(page.locator('#frozen_volume'), '--kxed-slider-rail'), readonly, `${mode.name}: the readonly slider rail`)
      assert.equal(await computed(root, 'background-color'), readonly, `${mode.name}: the readonly segmented groove`)
      const groove = (name) => computed(page.locator(`[data-livecell-field="${name}"] div.kxed-segmented`), 'background-color')
      const track = (id) => computed(page.locator(id), 'background-color')
      const rail = (id, property = '--kxed-slider-rail') => resolvedColor(page.locator(id), property)
      for (const [what, locked, editable, disabled] of [
        ['segmented groove', await groove('frozen_view'), await groove('draft_view'), await groove('archived_view')],
        ['off switch track', await track('#frozen_muted'), await track('#draft_muted'), await track('#archived_muted')],
        ['slider rail', await rail('#frozen_volume'), await rail('#draft_volume'), await rail('#archived_volume', '--kxed-slider-track')],
      ]) {
        if (what !== 'segmented groove' && !(what === 'off switch track' && mode === DARK)) assert.notEqual(locked, editable, `${mode.name}: the readonly ${what} differs from an editable one`)
        assert.notEqual(locked, disabled, `${mode.name}: the readonly ${what} differs from a disabled one`)
      }
      for (const token of ['--kxed-body', '--kxed-surface']) {
        assert.notEqual(readonly, await tokenColor(page, token), `${mode.name}: readonly is visible against ${token}`)
      }
      assert.notEqual(readonly, await tokenColor(page, '--kxed-disabled'), `${mode.name}: readonly differs from disabled`)
      assert.notEqual(await computed(page.locator('#frozen_view-0 + .kxed-segmented-item'), 'box-shadow'), 'none', `${mode.name}: the selected segment keeps its indicator`)
    })
  }
})

// 只读 SegmentedControl 点不动；禁用的底槽与选中项取 --kxed-disabled，选中项是内描边而不是凸起的白色指示块。
test('a readonly segmented control ignores clicks and a disabled one is drawn with disabled tokens', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    await page.locator('label[for="frozen_view-1"]').click({ force: true })
    assert.equal(await page.locator('#frozen_view-0').evaluate((input) => input.checked), true, 'the readonly segmented control keeps its value')
    const disabled = await tokenColor(page, '--kxed-disabled')
    const selected = page.locator('#archived_view-0 + .kxed-segmented-item')
    assert.equal(await computed(page.locator('[data-livecell-field="archived_view"] div.kxed-segmented'), 'background-color'), disabled)
    assert.equal(await computed(selected, 'background-color'), disabled)
    assert.ok((await computed(selected, 'box-shadow')).includes('inset'), 'the disabled selected segment is outlined, not raised')
  })
})

// 可搜索 Select 的已选项悬停时保持 primary-light 底，未选项悬停取 default-hover，与 Cascader 和 TreeSelect 一致。
test('hovering the selected option of a searchable select keeps its selected fill', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const option = (selected) => page.locator(`[data-livecell-field="plan"] .kxed-select-option[aria-selected="${selected}"]`)
    await page.locator('[data-livecell-field="plan"] .kxed-select-trigger').click()
    await option(true).hover()
    assert.equal(await computed(option(true), 'background-color'), await tokenColor(page, '--kxed-primary-light'))
    await option(false).hover()
    assert.equal(await computed(option(false), 'background-color'), await tokenColor(page, '--kxed-default-hover'))
  })
})

// 条目没有 id 的 Repeater：调整顺序与删除之后，去掉 readonly 改 SKU 的写入随下一个动作送到服务端，仍被丢弃。
test('a readonly child of an unkeyed repeater stays locked after reorder and remove', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const lines = page.locator('[data-livecell-field="audited_lines"]')
    const stored = page.locator('[data-livecell-field="audited_stored"]')
    const button = (label, index) => lines.locator(`button[aria-label="${label}"][data-livecell-params^='["audited_lines",${index},']`)
    // 同一行的可编辑 Note 一起改：Note 落地而 SKU 不变，证明篡改的写入送到了服务端并被丢弃。
    const tamper = async (index, note) => {
      const sku = page.locator(`input[name="audited_lines.${index}.sku"]`)
      await sku.evaluate((input) => input.removeAttribute('readonly'))
      await sku.fill('HACK')
      await page.locator(`input[name="audited_lines.${index}.note"]`).fill(note)
    }
    await button('Move down', 0).click()
    await assert.doesNotReject(stored.filter({ hasText: 'B-2:,A-1:,C-3:' }).waitFor())
    await tamper(0, 'first')
    await button('Remove', 2).click()
    await assert.doesNotReject(stored.filter({ hasText: /B-2:first,A-1:(?!,)/ }).waitFor())
    await tamper(1, 'second')
    await button('Move up', 1).click()
    await assert.doesNotReject(stored.filter({ hasText: /A-1:second,B-2:first(?!,)/ }).waitFor())
  })
})
