import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

// 页面里的 Alpine 是完整运行时，源码的 AlpineRuntime 只声明了 runtime 自己用到的部分。
type AlpineWindow = typeof window & { Alpine: { initTree(element: Element): void; $data(element: Element): { left: number } } }

const NOTE = `<div id="note" x-data="kxedNotification({ms:500})"><p>saved</p><button type="button" data-kxed-notification-dismiss x-data="{clicks:0}" x-on:click="clicks = clicks + 1" x-text="clicks"></button></div>`

it('关闭聚焦中的通知后，其他通知继续计时并到点关闭', async () => {
  await within('<div class="kxed-notifications" id="host"></div>', async (page) => {
    await page.evaluate((note) => {
      const host = window.element('#host')
      host.innerHTML = note.replace('id="note"', 'id="closed"') + note
      ;(window as AlpineWindow).Alpine.initTree(host)
      window.element('#closed button').focus()
      window.element('#closed').remove()
    }, NOTE)
    await expect(page.waitForFunction(() => window.element('#note [data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })).resolves.not.toThrow()
  })
})

it('键盘焦点停在通知上时暂停计时，Tab 移开后到点关闭', async () => {
  await within('<button type="button">before</button><div class="kxed-notifications" id="host"></div><button type="button">after</button>', async (page) => {
    await page.getByRole('button', { name: 'before' }).focus()
    await page.evaluate((note) => {
      window.element('#host').innerHTML = note
      ;(window as AlpineWindow).Alpine.initTree(window.element('#host'))
    }, NOTE)
    await page.keyboard.press('Tab')
    await page.waitForTimeout(800)
    expect(await page.getByRole('button', { name: '0', exact: true }).evaluate((button) => button === document.activeElement)).toBeTruthy()
    await page.keyboard.press('Tab')
    await expect(page.getByRole('button', { name: '1', exact: true }).waitFor({ timeout: 4_000 })).resolves.not.toThrow()
  })
})

it('kxedNotification 悬停时暂停计时，到点后点击自己的关闭控件', async () => {
  await within('<div id="host"></div>', async (page) => {
    // 计时从 init 开始；挂载、init 与 mouseenter 放在同一个 task 里，第一次 tick 一定排在停表之后，悬停期间不会到点。
    const left = await page.evaluate((note) => {
      window.element('#host').innerHTML = note
      const root = window.element('#note')
      ;(window as AlpineWindow).Alpine.initTree(root)
      root.dispatchEvent(new MouseEvent('mouseenter'))
      return (window as AlpineWindow).Alpine.$data(root).left
    }, NOTE)
    expect(left).toBe(500)
    await page.waitForTimeout(800)
    expect(await page.textContent('[data-kxed-notification-dismiss]')).toBe('0')
    expect(await page.evaluate(() => (window as AlpineWindow).Alpine.$data(window.element('#note')).left)).toBe(500)
    await page.dispatchEvent('#note', 'mouseleave')
    await page.waitForFunction(() => window.element('[data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })
  })
})
