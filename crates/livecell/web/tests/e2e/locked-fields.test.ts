import { readFileSync } from 'node:fs'
import { buffer } from 'node:stream/consumers'
import type { Browser, Locator } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { WEB } from '#tests/paths'
import { MODES, computed, launch, open, tokenColor, within } from './support'

// /components 上锁定的集合、文本与选择类字段：按 DOM 属性、计算样式与真实点击和按键核对锁定不可绕过、外观随状态区分。
const [LIGHT, DARK] = MODES
const PATH = '/components'
let browser: Browser

// 元素上的颜色类自定义属性按当前配色解析成计算色，与 tokenColor 的结果同一种写法。
const resolvedColor = (locator: Locator, property: string) =>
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
it('锁定的集合字段没有集合按钮，lg 字段的行内按钮随字段放大', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const field = (name: string) => page.locator(`[data-livecell-field="${name}"]`)
    for (const name of ['shipped_lines', 'frozen_meta', 'frozen_sections', 'locked_files']) {
      expect(await field(name).locator('button[data-livecell-click]').count(), `${name} 没有集合按钮`).toBe(0)
    }
    expect(
      await field('frozen_sections')
        .locator('input[name$=".headline"]')
        .evaluate((input: HTMLInputElement) => input.readOnly || input.disabled),
      'builder 的子控件随只读的 builder 锁定',
    ).toBe(true)
    expect(
      await field('locked_files')
        .locator('input[type="file"]')
        .evaluate((input: HTMLInputElement) => input.disabled),
      '禁用的上传字段没有可用的文件选择框',
    ).toBe(true)
    const file = field('locked_files').locator('.kxed-file-item')
    expect(await file.count(), '锁定的上传字段列出已有文件').toBe(1)
    expect(await file.locator('button').count(), '已有文件没有删除、排序与上传按钮').toBe(0)
    expect(await file.locator('a[download="contract.pdf"]').count(), '已有文件保留下载链接').toBe(1)
    const [download] = await Promise.all([page.waitForEvent('download'), file.locator('a[download]').click()])
    expect(download.suggestedFilename()).toBe('contract.pdf')
    const expected = readFileSync(WEB + '../../../examples/livecell-foundation/assets/contract.pdf')
    expect(await buffer(await download.createReadStream())).toStrictEqual(expected)
    const emails = field('shipped_lines').locator('input[name$=".email"]')
    expect(await emails.count()).toBe(2)
    expect(await emails.evaluateAll((inputs: HTMLInputElement[]) => inputs.every((input) => input.disabled)), 'repeater 的子控件随禁用的 repeater 锁定').toBe(true)
    expect(
      await field('frozen_meta')
        .locator('input[value="prod"]')
        .evaluate((input: HTMLInputElement) => input.readOnly),
    ).toBe(true)

    const large = await page.evaluate(() => {
      const size = (selector: string) => {
        const element = window.element(selector)
        return { height: Math.round(element.getBoundingClientRect().height), font: getComputedStyle(element).fontSize }
      }
      return { action: size('[data-livecell-field="contacts_lg"] .kxed-repeater-actions button'), reveal: size('[data-livecell-field="secret_lg"] .kxed-affix .kxed-reveal-toggle'), input: size('[data-livecell-field="secret_lg"] .kxed-input') }
    })
    expect(large.action.font, 'repeater 按钮取 lg 字号').toBe(large.input.font)
    expect(large.reveal.font, '密码显示键取 lg 字号').toBe(large.input.font)
    // 档位已改名：md 字段的条目图标键比字段高一档为 34px（默认 sm 字段为 28px），密码显示键取 md 的 28px（sm 为 26px）。
    expect(large.action.height > 28 && large.reveal.height > 26, `行内按钮随 lg 字段放大: ${JSON.stringify(large)}`).toBeTruthy()
  })
})

// 只读的 TextInput、MarkdownEditor 与 RichText 照 Mantine 与可编辑同底（只隐藏插入光标），禁用的三者同取 --kxed-disabled 底；编辑器的工具栏按钮两种都不可点。
it('只读与禁用的文本、markdown、富文本字段在各自状态下锁定外观一致', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const background = (name: string, shell: string) => computed(page.locator(`[data-livecell-field="${name}"] ${shell}`), 'background-color')
    const readonly = await tokenColor(page, '--kxed-surface')
    const disabled = await tokenColor(page, '--kxed-disabled')
    expect(readonly, '禁用底色与可编辑的外壳不同').not.toBe(disabled)
    for (const [name, shell, expected] of [
      ['frozen_code', '.kxed-input-wrap', readonly],
      ['frozen_notes', '.kxed-markdown-wrap', readonly],
      ['frozen_body', '.kxed-rich-text-editor', readonly],
      ['archived_code', '.kxed-input-wrap', disabled],
      ['archived_notes', '.kxed-markdown-wrap', disabled],
      ['archived_body', '.kxed-rich-text-editor', disabled],
    ]) {
      expect(await background(name, shell), `${name} 外壳底色`).toBe(expected)
    }
    for (const name of ['frozen_notes', 'archived_notes']) {
      const buttons = page.locator(`[data-livecell-field="${name}"] .kxed-markdown-toolbar button`)
      expect((await buttons.count()) > 0, `${name} 渲染出工具栏`).toBeTruthy()
      expect(await buttons.evaluateAll((all: HTMLButtonElement[]) => all.every((button) => button.disabled && getComputedStyle(button).cursor === 'not-allowed')), `${name} 工具栏按钮已锁定`).toBe(true)
    }
    // 全选、全屏与打印不改内容，只读时 Jodit 让它们可用，这里只看会改内容的按钮。
    for (const name of ['frozen_body', 'archived_body']) {
      for (const tool of ['bold', 'link', 'undo', 'redo']) {
        // 工具栏建好后，Jodit 过一小会儿才把按钮状态刷成锁定。
        const locked = page.locator(`[data-livecell-field="${name}"] .jodit-toolbar-button_${tool} button:disabled`).first()
        await locked.waitFor({ timeout: 4_000 }).catch(() => expect.unreachable(`${name} ${tool} 应处于锁定状态`))
      }
    }
    expect(await page.locator('#frozen_code').evaluate((input: HTMLInputElement) => input.readOnly && !input.disabled)).toBe(true)
  })
})

// 选择类与自定义取色/滑块/下拉控件在只读态下拦截鼠标与键盘修改，保持原值与只读外观而不呈现禁用色。
it('只读的复选框、开关、下拉、单选、滑块与取色器忽略点击和按键', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const valueSelectors = ['#frozen_agree', '#frozen_active', '#frozen_status', '#frozen_tier-0', '#frozen_tier-1', '#frozen_volume', '#frozen_color']
    const values = () =>
      page.evaluate(
        (all) =>
          all.map((selector) => {
            const control = window.element<HTMLInputElement>(selector)
            return ['checkbox', 'radio'].includes(control.type) ? control.checked : control.value
          }),
        valueSelectors,
      )
    const before = await values()
    expect(before).toStrictEqual([true, true, 'open', true, false, '40', '#228be6'])
    const interactiveTargets: [string, string | null, string | null][] = [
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
      if (readonlyMarker) expect(await control.getAttribute('data-kxed-readonly'), `${selector} 渲染为只读`).toBe(readonlyMarker)
      if (readonlyMarker) expect(await control.getAttribute('aria-readonly'), `${selector} 只在 ARIA 允许处带 aria-readonly`).toBe(announced)
      const box = defined(await control.boundingBox(), selector)
      await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
      await control.evaluate((element) => element.focus())
      for (const key of ['Space', 'ArrowDown', 'Enter']) await page.keyboard.press(key)
    }
    expect(await page.locator('#frozen_color').evaluate((input: HTMLInputElement) => input.readOnly && !input.disabled)).toBe(true)
    expect(await values(), '没有只读选择类控件改了值').toStrictEqual(before)
    for (const selector of ['#frozen_agree', '#frozen_active', '#frozen_tier-1', '[data-livecell-field="frozen_status"] .kxed-select-trigger', '[data-livecell-field="frozen_volume"] .kxed-slider-thumb', '[data-livecell-field="frozen_color"] .kxed-color-swatch-trigger']) {
      expect(await computed(page.locator(selector), 'cursor'), `${selector} 看起来不可点`).toBe('default')
    }
    expect(await computed(page.locator('[data-livecell-field="frozen_status"] .kxed-select-trigger'), 'opacity'), '只读下拉的文字不像禁用那样变淡').toBe('1')
    expect(await computed(page.locator('#frozen_tier-1'), 'background-color')).toBe(await tokenColor(page, '--kxed-readonly'))
    // 选择器触发器与取色输入框的只读底照 Mantine 与可编辑相同。
    expect(await computed(page.locator('[data-livecell-field="frozen_status"] .kxed-select-trigger'), 'background-color')).toBe(await tokenColor(page, '--kxed-surface'))
    expect(await computed(page.locator('[data-livecell-field="frozen_color"] .kxed-input-wrap'), 'background-color')).toBe(await tokenColor(page, '--kxed-surface'))
  })
})

// 只读的关闭 Switch、Slider 底轨与 SegmentedControl 底槽取 --kxed-readonly，开启的轨道与选中指示块保留；两种配色下只读底都不同于禁用底、页面底色与可编辑的关闭轨道和底轨。
// SegmentedControl 只读只换光标不换底，亮色下只读底槽与可编辑底槽同为 gray-1，所以底槽不比可编辑；只读底与 subtle 同档，也不比。
// 暗色下 Switch 关闭轨道照 Mantine 取 dark-5，与 --kxed-readonly 同值，所以暗色的关闭轨道也不比可编辑。
it('只读的开关、滑块与 SegmentedControl 取只读底色并保留选中状态', async () => {
  for (const mode of [LIGHT, DARK]) {
    await within(await open(browser, PATH, mode), async (page) => {
      const readonly = await tokenColor(page, '--kxed-readonly')
      const root = page.locator('[data-livecell-field="frozen_view"] div.kxed-segmented')
      expect(await computed(page.locator('#frozen_muted'), 'background-color'), `${mode.name}: 关闭的只读开关轨道`).toBe(readonly)
      expect(await computed(page.locator('#frozen_active'), 'background-color'), `${mode.name}: 开启的只读开关保留主色轨道`).toBe(await tokenColor(page, '--kxed-primary'))
      expect(await resolvedColor(page.locator('#frozen_volume'), '--kxed-slider-rail'), `${mode.name}: 只读滑块底轨`).toBe(readonly)
      expect(await computed(root, 'background-color'), `${mode.name}: 只读 SegmentedControl 底槽`).toBe(readonly)
      const groove = (name: string) => computed(page.locator(`[data-livecell-field="${name}"] div.kxed-segmented`), 'background-color')
      const track = (id: string) => computed(page.locator(id), 'background-color')
      const rail = (id: string, property = '--kxed-slider-rail') => resolvedColor(page.locator(id), property)
      for (const [what, locked, editable, disabled] of [
        ['segmented groove', await groove('frozen_view'), await groove('draft_view'), await groove('archived_view')],
        ['off switch track', await track('#frozen_muted'), await track('#draft_muted'), await track('#archived_muted')],
        ['slider rail', await rail('#frozen_volume'), await rail('#draft_volume'), await rail('#archived_volume', '--kxed-slider-track')],
      ]) {
        if (what !== 'segmented groove' && !(what === 'off switch track' && mode === DARK)) expect(locked, `${mode.name}: 只读的 ${what} 与可编辑的不同`).not.toBe(editable)
        expect(locked, `${mode.name}: 只读的 ${what} 与禁用的不同`).not.toBe(disabled)
      }
      for (const token of ['--kxed-body', '--kxed-surface']) {
        expect(readonly, `${mode.name}: 只读底色在 ${token} 上看得出`).not.toBe(await tokenColor(page, token))
      }
      expect(readonly, `${mode.name}: 只读与禁用不同`).not.toBe(await tokenColor(page, '--kxed-disabled'))
      expect(await computed(page.locator('#frozen_view-0 + .kxed-segmented-item'), 'box-shadow'), `${mode.name}: 选中项保留指示块`).not.toBe('none')
    })
  }
})

// 只读 SegmentedControl 点不动；禁用的底槽与选中项取 --kxed-disabled，选中项是内描边而不是凸起的白色指示块。
it('只读 SegmentedControl 忽略点击，禁用的用禁用 token 绘制', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    await page.locator('label[for="frozen_view-1"]').click({ force: true })
    expect(await page.locator('#frozen_view-0').evaluate((input: HTMLInputElement) => input.checked), '只读 SegmentedControl 保持原值').toBe(true)
    const disabled = await tokenColor(page, '--kxed-disabled')
    const selected = page.locator('#archived_view-0 + .kxed-segmented-item')
    expect(await computed(page.locator('[data-livecell-field="archived_view"] div.kxed-segmented'), 'background-color')).toBe(disabled)
    expect(await computed(selected, 'background-color')).toBe(disabled)
    expect((await computed(selected, 'box-shadow')).includes('inset'), '禁用的选中项是内描边，不凸起').toBeTruthy()
  })
})

// 可搜索 Select 的已选项悬停时保持 primary-light 底，未选项悬停取 default-hover，与 Cascader 和 TreeSelect 一致。
it('悬停可搜索 Select 的已选项时保持选中底色', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const option = (selected: boolean) => page.locator(`[data-livecell-field="plan"] .kxed-select-option[aria-selected="${selected}"]`)
    await page.locator('[data-livecell-field="plan"] .kxed-select-trigger').click()
    await option(true).hover()
    expect(await computed(option(true), 'background-color')).toBe(await tokenColor(page, '--kxed-primary-light'))
    await option(false).hover()
    expect(await computed(option(false), 'background-color')).toBe(await tokenColor(page, '--kxed-default-hover'))
  })
})

// 条目没有 id 的 Repeater：调整顺序与删除之后，去掉 readonly 改 SKU 的写入随下一个动作送到服务端，仍被丢弃。
it('条目没有 id 的 Repeater 经排序和删除后，只读子字段仍然锁定', async () => {
  await within(await open(browser, PATH, LIGHT), async (page) => {
    const lines = page.locator('[data-livecell-field="audited_lines"]')
    const stored = page.locator('[data-livecell-field="audited_stored"]')
    const button = (label: string, index: number) => lines.locator(`button[aria-label="${label}"][data-livecell-params^='["audited_lines",${index},']`)
    // 同一行的可编辑 Note 一起改：Note 落地而 SKU 不变，证明篡改的写入送到了服务端并被丢弃。
    const tamper = async (index: number, note: string) => {
      const sku = page.locator(`input[name="audited_lines.${index}.sku"]`)
      await sku.evaluate((input) => input.removeAttribute('readonly'))
      await sku.fill('HACK')
      await page.locator(`input[name="audited_lines.${index}.note"]`).fill(note)
    }
    await button('Move down', 0).click()
    await expect(stored.filter({ hasText: 'B-2:,A-1:,C-3:' }).waitFor()).resolves.not.toThrow()
    await tamper(0, 'first')
    await button('Remove', 2).click()
    await expect(stored.filter({ hasText: /B-2:first,A-1:(?!,)/ }).waitFor()).resolves.not.toThrow()
    await tamper(1, 'second')
    await button('Move up', 1).click()
    await expect(stored.filter({ hasText: /A-1:second,B-2:first(?!,)/ }).waitFor()).resolves.not.toThrow()
  })
})
