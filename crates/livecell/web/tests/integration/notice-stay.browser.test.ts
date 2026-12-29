import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const BUTTON = '<button id="copy" type="button" data-livecell-copy="token-123">copy</button>'
const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
const denied = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.reject(new Error('denied')) } })

it('复制成功的提示停留 5 秒，指针或键盘焦点停在上面时暂停计时', async () => {
  await within(
    BUTTON,
    async (page) => {
      const toast = page.locator('.kxed-notification')
      await page.clock.install()
      await page.click('#copy')
      await toast.waitFor()
      await page.clock.runFor(4_500)
      expect(await toast.count()).toBe(1)
      await toast.hover()
      await page.clock.runFor(10_000)
      expect(await toast.count(), '指针停在提示上').toBe(1)
      await toast.getByRole('button').focus()
      await page.mouse.move(0, 0)
      await page.clock.runFor(10_000)
      expect(await toast.count(), '焦点停在提示上').toBe(1)
      await page.focus('#copy')
      await page.clock.runFor(4_500)
      expect(await toast.count(), '离开后按完整时长重新计').toBe(1)
      await page.clock.runFor(1_000)
      expect(await toast.count()).toBe(0)
    },
    { init: granted },
  )
})

it('复制失败的提示不自动消失，再次失败只换一条，由关闭键收起', async () => {
  await within(
    BUTTON,
    async (page) => {
      const toast = page.locator('.kxed-notification[data-level="danger"]')
      await page.clock.install()
      await page.click('#copy')
      await toast.waitFor()
      await page.clock.runFor(60_000)
      expect(await toast.count()).toBe(1)
      await page.focus('#copy')
      await page.keyboard.press('Enter')
      await page.clock.runFor(1_000)
      expect(await toast.count()).toBe(1)
      await toast.getByRole('button').click()
      expect(await toast.count()).toBe(0)
    },
    { init: denied },
  )
})
