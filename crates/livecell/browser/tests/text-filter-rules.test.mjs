import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser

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

test('a rule on a text filter shows its error in a panel without a form shell', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    const input = page.locator('[id="$table.items.f_code"]')
    const error = page.locator('[id="$table.items.f_code-error"]')
    await input.fill('ab')
    await input.blur()
    await error.waitFor({ state: 'visible' })
    assert.equal(await error.textContent(), 'The Code field must be at least 3 characters')
    assert.equal(await input.getAttribute('aria-invalid'), 'true')
    await input.fill('abc')
    await error.waitFor({ state: 'hidden' })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
