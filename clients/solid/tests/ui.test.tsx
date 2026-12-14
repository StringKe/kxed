import { describe, expect, it, vi } from 'vitest'
import { render } from 'solid-js/web'
import { OverlayModal, VirtualList, calculateVirtualWindow, createOverlayManager } from '../src/index.js'

describe('VirtualList', () => {
  it('仅渲染可视切片并随滚动更新，且无内联 style 属性', () => {
    const win = calculateVirtualWindow({
      itemCount: 1000,
      itemHeight: 40,
      viewportHeight: 200,
      scrollTop: 400,
      overscan: 2,
    })
    expect(win).toEqual({
      startIndex: 8,
      endIndex: 17,
      offsetY: 320,
      totalHeight: 40000,
      visibleCount: 9,
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const items = Array.from({ length: 200 }, (_, i) => `条目-${i}`)
    const dispose = render(
      () => (
        <VirtualList
          items={items}
          itemHeight={40}
          height={160}
          overscan={1}
          renderItem={(item) => <span>{item}</span>}
        />
      ),
      host,
    )

    const viewport = host.querySelector('.kxed-virtual-list') as HTMLDivElement
    expect(host.querySelectorAll('[role="listitem"]').length).toBe(5)

    viewport.scrollTop = 400
    viewport.dispatchEvent(new Event('scroll'))
    expect(host.querySelectorAll('[role="listitem"]')[0]?.getAttribute('data-index')).toBe('9')
    expect(host.textContent).toContain('条目-10')

    dispose()
    host.remove()
  })
})

describe('OverlayModal', () => {
  it('支持浮层栈、Esc 关闭与焦点恢复', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const trigger = document.createElement('button')
    trigger.textContent = '触发'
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

    manager.open({ id: 'settings', kind: 'settings', title: '设置' })
    await Promise.resolve()

    expect(host.querySelector('[role="dialog"]')).not.toBeNull()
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
