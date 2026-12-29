import { expect, it } from 'vite-plus/test'
import { expectReached } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const swatch = (index: number) => `<button type="button" id="swatch-${index}" data-kxed-color-swatch="#0000${String(index).padStart(2, '0')}" role="option" aria-label="#0000${String(index).padStart(2, '0')}" aria-selected="false" tabindex="${index === 0 ? 0 : -1}"></button>`

// 与 SDUI ColorPicker 的浮层同构。
const body = `
  <div x-data="kxedPicker()" data-livecell-color-picker="" data-kxed-hue="0" data-kxed-sat="50" data-kxed-val="50" x-on:keydown.escape="escape($event)">
    <button type="button" id="trigger" class="kxed-color-swatch-trigger" aria-label="Color" x-on:click="toggle()">open</button>
    <input type="text" class="kxed-color-input" aria-label="Hex">
    <div class="kxed-picker-popup kxed-color-popover" x-show="open" x-cloak="">
      <div role="slider" tabindex="0" aria-label="Saturation and brightness" aria-valuemin="0" aria-valuemax="100" aria-valuenow="50" data-kxed-color-sat="" data-kxed-valuetext="Saturation {s}%, brightness {v}%">panel</div>
      <div role="slider" tabindex="0" aria-label="Hue" aria-valuemin="0" aria-valuemax="360" aria-valuenow="0" data-kxed-color-hue="">hue</div>
      <div role="listbox" aria-label="Preset colors">${Array.from({ length: 14 }, (_, index) => swatch(index)).join('')}</div>
    </div>
  </div>`

it('方向键调整饱和度、亮度与色相并更新 aria-valuetext，色块用方向键移动、Enter 选中', async () => {
  await within(body, async (page) => {
    await page.getByRole('button', { name: 'Color' }).click()
    const panel = page.getByRole('slider', { name: 'Saturation and brightness' })
    await panel.focus()
    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('ArrowUp')
    expect(await panel.getAttribute('aria-valuetext')).toBe('Saturation 52%, brightness 52%')
    expect(await panel.getAttribute('aria-valuenow')).toBe('52')
    const hue = page.getByRole('slider', { name: 'Hue' })
    await hue.focus()
    await page.keyboard.press('ArrowRight')
    expect(await hue.getAttribute('aria-valuetext')).toBe('5°')

    await page.getByRole('option', { name: '#000000' }).focus()
    await page.keyboard.press('ArrowRight')
    await expectReached(page, '', 'swatch-1')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'swatch-8')
    await page.keyboard.press('Enter')
    expect(await page.getByRole('textbox', { name: 'Hex' }).inputValue()).toBe('#000008')
    expect(await page.getByRole('option', { name: '#000008' }).getAttribute('aria-selected')).toBe('true')
    expect(await page.getByRole('option', { name: '#000008' }).getAttribute('tabindex')).toBe('0')
    await page.keyboard.press('Escape')
    await expectReached(page, '', 'trigger')
  })
})
