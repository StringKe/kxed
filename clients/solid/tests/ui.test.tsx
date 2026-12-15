import { describe, expect, it, vi } from 'vitest'
import { flush } from 'solid-js'
import { render } from '@solidjs/web'
import { OverlayModal, VirtualList, calculateVirtualWindow, createOverlayManager } from '../src/index.js'

describe('VirtualList', () => {
  it('万条列表仅渲染可视切片，滚动性能稳定且零内联 style', () => {
    const win = calculateVirtualWindow({
      itemCount: 10_000,
      itemHeight: 40,
      viewportHeight: 200,
      scrollTop: 4000,
      overscan: 2,
    })
    expect(win).toEqual({
      startIndex: 98,
      endIndex: 107,
      offsetY: 3920,
      totalHeight: 400_000,
      visibleCount: 9,
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const items = Array.from({ length: 10_000 }, (_, i) => `条目-${i}`)

    const t0 = performance.now()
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

    for (let step = 1; step <= 20; step += 1) {
      viewport.scrollTop = step * 16_000
      viewport.dispatchEvent(new Event('scroll'))
      flush()
      expect(host.querySelectorAll('[role="listitem"]').length).toBeLessThanOrEqual(7)
    }
    const elapsedMs = performance.now() - t0
    expect(elapsedMs).toBeLessThan(1000)
    expect(host.textContent).toContain('条目-8000')
    for (const el of host.querySelectorAll('[style]')) {
      const cssText = el.getAttribute('style') ?? ''
      expect(cssText).not.toMatch(/(?:^|;)\s*(?:height|top|transform|width|position)\s*:/)
      expect(cssText).toContain('--kxed-vl-')
    }

    dispose()
    host.remove()
  })
})

describe('OverlayModal', () => {
  it('支持浮层栈、Tab 焦点闭环、dismissible=false 阻断、Esc 关闭与焦点恢复', async () => {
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
          renderContent={(entry) => (
            <div>
              <button type="button" data-btn="first">{entry.title}</button>
              <button type="button" data-btn="last">确认</button>
            </div>
          )}
        />
      ),
      host,
    )

    manager.open({ id: 'locked', kind: 'notice', title: '强制公告', dismissible: false })
    await Promise.resolve()
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(manager.has('locked')).toBe(true)

    manager.open({ id: 'settings', kind: 'settings', title: '设置' })
    await Promise.resolve()
    const closeBtn = host.querySelector('.kxed-overlay-close') as HTMLButtonElement
    const lastBtn = host.querySelector('[data-btn="last"]') as HTMLButtonElement
    expect(document.activeElement).toBe(closeBtn)

    // Shift+Tab 从首焦回绕到末焦，Tab 从末焦回绕到首焦
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true }))
    expect(document.activeElement).toBe(lastBtn)
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true }))
    expect(document.activeElement).toBe(closeBtn)

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(manager.top()?.id).toBe('locked')
    expect(onClose).toHaveBeenCalledTimes(1)

    manager.close('locked', true)
    await Promise.resolve()
    expect(manager.isOpen()).toBe(false)
    expect(document.activeElement).toBe(trigger)

    dispose()
    manager.dispose()
    host.remove()
    trigger.remove()
  })
})
