import { describe, expect, it, vi } from 'vitest'
import { render } from 'solid-js/web'
import { OverlayModal, createOverlayManager } from '../src/overlay_modal'

describe('createOverlayManager', () => {
  it('支持入栈、同 id 置顶更新与按序出栈', () => {
    const manager = createOverlayManager()
    expect(manager.isOpen()).toBe(false)

    const id1 = manager.open({ id: 'rules', kind: 'rules', title: '规则说明' })
    const id2 = manager.open({ id: 'history', kind: 'history', title: '历史记录' })
    expect(id1).toBe('rules')
    expect(id2).toBe('history')
    expect(manager.stack().length).toBe(2)
    expect(manager.top()?.id).toBe('history')
    expect(manager.has('rules')).toBe(true)

    // 重复打开同 id 应更新条目并移至栈顶
    manager.open({ id: 'rules', kind: 'rules', title: '新规则' })
    expect(manager.stack().length).toBe(2)
    expect(manager.top()?.id).toBe('rules')
    expect(manager.top()?.title).toBe('新规则')

    expect(manager.closeTop()).toBe(true)
    expect(manager.top()?.id).toBe('history')

    manager.clear()
    expect(manager.isOpen()).toBe(false)
    manager.dispose()
  })

  it('尊重 dismissible=false 并在 force=true 时允许强制关闭', () => {
    const manager = createOverlayManager()
    manager.open({ id: 'locked', kind: 'notice', title: '强制提示', dismissible: false })
    expect(manager.closeTop()).toBe(false)
    expect(manager.has('locked')).toBe(true)

    expect(manager.close('locked', true)).toBe(true)
    expect(manager.isOpen()).toBe(false)
    manager.dispose()
  })
})

describe('OverlayModal', () => {
  it('响应 Esc 关闭并恢复打开前的焦点', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const trigger = document.createElement('button')
    trigger.textContent = '打开'
    document.body.appendChild(trigger)
    trigger.focus()

    const manager = createOverlayManager()
    const onClose = vi.fn()

    const dispose = render(
      () => (
        <OverlayModal
          manager={manager}
          onClose={onClose}
          renderContent={(entry) => <button type="button">{entry.title}</button>}
        />
      ),
      host,
    )

    manager.open({ id: 'settings', kind: 'settings', title: '声音设置' })
    await Promise.resolve()

    const dialog = host.querySelector('[role="dialog"]')
    expect(dialog).not.toBeNull()
    expect(host.textContent).toContain('声音设置')

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(manager.isOpen()).toBe(false)
    expect(onClose).toHaveBeenCalledTimes(1)
    expect(document.activeElement).toBe(trigger)

    dispose()
    manager.dispose()
    host.remove()
    trigger.remove()
  })
})
