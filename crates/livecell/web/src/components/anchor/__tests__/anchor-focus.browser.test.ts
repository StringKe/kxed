import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

it('用键盘点目录项后焦点落在目标章节，下一次 Tab 从章节里继续', async () => {
  const body = `<nav data-livecell-anchor="" data-offset="0" aria-label="On this page"><a href="#usage" data-kxed-anchor-target="usage">Usage</a><a href="#install" data-kxed-anchor-target="install">Install</a></nav>
    <div style="height:1200px"></div><section id="usage" aria-label="Usage"><button type="button">Copy</button></section><section id="install" style="height:1200px"></section>`
  await within(body, async (page) => {
    await page.keyboard.press('Tab')
    await page.keyboard.press('Enter')
    const focused = (role: 'region' | 'button', name: string) => page.getByRole(role, { name }).evaluate((element) => element === document.activeElement)
    expect(await focused('region', 'Usage')).toBe(true)
    await page.keyboard.press('Tab')
    expect(await focused('button', 'Copy')).toBe(true)
  })
})
