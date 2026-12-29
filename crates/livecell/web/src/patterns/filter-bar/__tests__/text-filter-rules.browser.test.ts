import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 `TextFilter::make("code").rule(Rule::min_length(3))` 的服务端输出一致，页面里没有 form 外壳。
const body = `
  <div class="kxed-field" data-livecell-field="$table.items.f_code" x-data="{}">
    <label id="$table.items.f_code-label" class="kxed-label kxed-sr-only" for="$table.items.f_code">Code</label>
    <div class="kxed-input-wrap"><input class="kxed-input kxed-text-input" minlength="3" data-livecell-model="field:$table.items.f_code" data-livecell-events="change" data-livecell-debounce="0" data-livecell-rules="[{&quot;message&quot;:&quot;The Code field must be at least 3 characters&quot;,&quot;rule&quot;:&quot;min_length&quot;,&quot;value&quot;:3}]" id="$table.items.f_code" type="text" name="$table.items.f_code" value=""></div>
    <p id="$table.items.f_code-error" class="kxed-error" data-livecell-error-for="$table.items.f_code" role="alert" hidden></p>
  </div>`

it('页面里没有 form 外壳时，文本筛选的规则不通过也显示错误', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const input = page.locator('[id="$table.items.f_code"]')
    const error = page.locator('[id="$table.items.f_code-error"]')
    await input.fill('ab')
    await input.blur()
    await error.waitFor({ state: 'visible' })
    expect(await error.textContent()).toBe('The Code field must be at least 3 characters')
    expect(await input.getAttribute('aria-invalid')).toBe('true')
    await input.fill('abc')
    await error.waitFor({ state: 'hidden' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
