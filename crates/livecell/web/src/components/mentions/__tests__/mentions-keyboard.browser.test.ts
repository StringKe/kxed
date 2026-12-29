import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const option = (index: number, value: string, label: string) => `<li id="note-listbox-${index}" class="kxed-picker-option" role="option" aria-selected="false" data-livecell-key="option:note-listbox:${value}" data-kxed-mention-value="${value}">${label}</li>`

// 与 SDUI Mentions 在有查询词时的输出同构。
const body = `
  <div class="kxed-picker-root" data-livecell-mentions="@">
    <textarea id="note" aria-label="Note" rows="4" role="combobox" aria-controls="note-listbox" aria-haspopup="listbox" aria-autocomplete="list" aria-expanded="true" data-livecell-combobox="note-listbox"></textarea>
    <input id="note-mention" type="hidden" data-kxed-mention-query="">
    <div class="kxed-picker-popup">
      <ul id="note-listbox" class="kxed-picker-list" role="listbox" aria-label="Mentions">${option(0, 'alice', 'Alice')}${option(1, 'albert', 'Albert')}</ul>
    </div>
  </div>`

it('输入前缀后方向键移动当前项、Enter 插入且焦点留在文本框，Escape 清掉查询词', async () => {
  await within(body, async (page) => {
    const note = page.getByRole('combobox', { name: 'Note' })
    const query = page.locator('#note-mention')
    await note.focus()
    await page.keyboard.type('hi @al')
    expect(await query.inputValue()).toBe('@al')

    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('ArrowDown')
    expect(await note.getAttribute('aria-activedescendant')).toBe('note-listbox-1')
    await page.keyboard.press('ArrowUp')
    expect(await note.getAttribute('aria-activedescendant')).toBe('note-listbox-0')
    await page.keyboard.press('Enter')
    expect(await note.inputValue()).toBe('hi @alice ')
    expect(await note.evaluate((element) => element === document.activeElement)).toBe(true)
    expect(await note.getAttribute('aria-activedescendant')).toBe(null)
    expect(await query.inputValue()).toBe('')

    await page.keyboard.type('@a')
    expect(await query.inputValue()).toBe('@a')
    await page.keyboard.press('Escape')
    expect(await query.inputValue()).toBe('')
    expect(await note.inputValue()).toBe('hi @alice @a')
    expect(await note.evaluate((element) => element === document.activeElement)).toBe(true)
  })
})
