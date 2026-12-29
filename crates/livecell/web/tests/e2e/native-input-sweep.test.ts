import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, launch, open } from './support'

// 全局 CSS 去掉了浏览器给 search、number、password 自带的清除键、加减键与显示密码键。这些是伪元素，读不到计算样式，只能按像素比：同一个框换成 type=text 后行尾必须一模一样。
// foundation 的每个页面都扫一遍：带 kxed- class 的 input 逐个比对，不带 class 的裸 input 不受全局规则覆盖，只允许已知的两类。
const [LIGHT] = MODES
const PAGES = ['/', '/users', '/detail', '/editors', '/events', '/panel', '/widgets', '/components', '/overlays', '/sizes', '/theme', '/plan', '/notes', '/action-positions']
const WITH_ACCESSORIES = new Set(['search', 'number', 'password'])
// 这些 type 的原生控件由 kxed 自己的控件取代，页面里出现任何实例都是回退到了浏览器控件。
const REPLACED_TYPES = new Set(['date', 'time', 'datetime-local', 'month', 'week', 'color', 'range'])

let browser: Browser
beforeAll(async () => {
  browser = await launch()
})
afterAll(async () => {
  await browser?.close()
})

function inventory(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll('input')].map((input, index) => {
      input.dataset.nativeSweep = String(index)
      const box = input.getBoundingClientRect()
      return {
        index,
        type: input.type,
        kxed: input.matches('[class*="kxed-"]'),
        visible: box.width > 0 && box.height > 0 && getComputedStyle(input).visibility !== 'hidden',
        // 隐藏载体是 hidden 的 text input，富文本的图片选择框带 hidden 属性，Jodit 工具栏里有一个不可见的焦点占位框。
        known: input.hidden || input.type === 'hidden' || input.name.startsWith('jodit-toolbar-focus-helper'),
        html: input.outerHTML.slice(0, 160),
      }
    }),
  )
}

// 搜索框的清除键只在有值且悬停或聚焦时出现，所以先写值再聚焦悬停；先按原 type 截行尾，再换成 text 截一次。
async function tails(page: Page, index: number, type: string) {
  const input = page.locator(`[data-native-sweep="${index}"]`)
  await input.scrollIntoViewIfNeeded()
  const shoot = async (as: string) => {
    await input.evaluate(
      (node: HTMLInputElement, [kind, value]: readonly [string, string]) => {
        node.type = kind
        node.value = value
      },
      [as, '12'] as const,
    )
    await input.focus()
    await input.hover()
    const box = defined(await input.boundingBox(), '输入框')
    const width = Math.min(40, box.width)
    return page.screenshot({ clip: { x: box.x + box.width - width, y: box.y, width, height: box.height } })
  }
  const native = await shoot(type)
  const plain = await shoot('text')
  await input.evaluate((node: HTMLElement) => node.blur())
  return { native, plain }
}

it('页面上每个 kxed input 都隐藏浏览器自带的清除键、加减键与显示密码键', async () => {
  const types = new Set<string>()
  const compared = new Set<string>()
  const unknownBare: string[] = []
  for (const path of PAGES) {
    const opened = await open(browser, path, LIGHT)
    try {
      // 聚焦时边框与阴影有过渡，前后两张截图会落在过渡的不同帧上。
      await opened.page.addStyleTag({ content: '* { transition: none !important }' })
      for (const input of await inventory(opened.page)) {
        types.add(input.type)
        if (!input.kxed && !input.known) unknownBare.push(`${path} ${input.html}`)
        if (!input.kxed || !input.visible || !WITH_ACCESSORIES.has(input.type)) continue
        const { native, plain } = await tails(opened.page, input.index, input.type)
        compared.add(input.type)
        expect(native.equals(plain), `${path} ${input.html} 行尾出现了浏览器自带的按键`).toBeTruthy()
      }
    } finally {
      await opened.close()
    }
  }
  // foundation 没有 type=number 的实例（NumberInput 用 type=text），number 由 src/components/input/__tests__/ 的孤立样例覆盖。
  expect(compared, '扫描没有比对到 search 与 password，用例失去意义').toStrictEqual(new Set(['password', 'search']))
  expect(
    [...types].filter((type) => REPLACED_TYPES.has(type)),
    '出现了应由 kxed 控件取代的原生 input type',
  ).toStrictEqual([])
  expect(unknownBare, '裸 input 不受全局清理规则覆盖：加上 kxed- class，或确认它没有原生附件后登记为已知类别').toStrictEqual([])
})
