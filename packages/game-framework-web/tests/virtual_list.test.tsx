import { describe, expect, it } from 'vitest'
import { render } from 'solid-js/web'
import { VirtualList, calculateVirtualWindow } from '../src/virtual_list'

describe('calculateVirtualWindow', () => {
  it('正确计算可视窗口切片与偏移量', () => {
    const win = calculateVirtualWindow({
      itemCount: 1000,
      itemHeight: 40,
      viewportHeight: 200,
      scrollTop: 400,
      overscan: 2,
    })

    expect(win.totalHeight).toBe(40000)
    expect(win.startIndex).toBe(8)
    expect(win.endIndex).toBe(17)
    expect(win.offsetY).toBe(320)
    expect(win.visibleCount).toBe(9)
  })

  it('安全处理空列表与越界滚动值', () => {
    const empty = calculateVirtualWindow({
      itemCount: 0,
      itemHeight: 40,
      viewportHeight: 200,
      scrollTop: 100,
    })
    expect(empty).toEqual({
      startIndex: 0,
      endIndex: 0,
      offsetY: 0,
      totalHeight: 0,
      visibleCount: 0,
    })

    const tail = calculateVirtualWindow({
      itemCount: 10,
      itemHeight: 50,
      viewportHeight: 200,
      scrollTop: 9999,
      overscan: 1,
    })
    expect(tail.startIndex).toBe(5)
    expect(tail.endIndex).toBe(10)
    expect(tail.offsetY).toBe(250)
  })
})

describe('VirtualList', () => {
  it('仅渲染可视切片并随滚动更新 DOM', () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const items = Array.from({ length: 200 }, (_, i) => `记录-${i}`)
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

    const viewport = host.querySelector('.gfw-virtual-list') as HTMLDivElement
    const initialItems = host.querySelectorAll('[role="listitem"]')
    expect(initialItems.length).toBe(5)
    expect(initialItems[0]?.getAttribute('data-index')).toBe('0')

    viewport.scrollTop = 400
    viewport.dispatchEvent(new Event('scroll'))

    const scrolledItems = host.querySelectorAll('[role="listitem"]')
    expect(scrolledItems[0]?.getAttribute('data-index')).toBe('9')
    expect(host.textContent).toContain('记录-10')

    dispose()
    host.remove()
  })
})
