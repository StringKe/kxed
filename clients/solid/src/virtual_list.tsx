import { For, Show, createEffect, createMemo, createSignal, onSettled } from 'solid-js'
import type { JSX } from '@solidjs/web'

export interface VirtualWindowInput {
  itemCount: number
  itemHeight: number
  viewportHeight: number
  scrollTop: number
  overscan?: number
}

export interface VirtualWindowResult {
  startIndex: number
  endIndex: number
  offsetY: number
  totalHeight: number
  visibleCount: number
}

/** 计算当前滚动位置对应的可视窗口切片区间与偏移量，所有边界均安全钳位。 */
export function calculateVirtualWindow(input: VirtualWindowInput): VirtualWindowResult {
  const itemCount = Math.max(0, Math.floor(input.itemCount))
  const itemHeight = Number.isFinite(input.itemHeight) && input.itemHeight > 0 ? input.itemHeight : 1
  const viewportHeight =
    Number.isFinite(input.viewportHeight) && input.viewportHeight > 0 ? input.viewportHeight : 0
  const overscan = Math.max(0, Math.floor(input.overscan ?? 3))

  if (itemCount === 0) {
    return {
      startIndex: 0,
      endIndex: 0,
      offsetY: 0,
      totalHeight: 0,
      visibleCount: 0,
    }
  }

  const totalHeight = itemCount * itemHeight
  const maxScrollTop = Math.max(0, totalHeight - viewportHeight)
  const clampedScrollTop = Math.max(0, Math.min(maxScrollTop, input.scrollTop || 0))

  const rawStart = Math.floor(clampedScrollTop / itemHeight)
  const visibleRows = Math.max(1, Math.ceil(viewportHeight / itemHeight))
  const startIndex = Math.max(0, rawStart - overscan)
  const endIndex = Math.min(itemCount, rawStart + visibleRows + overscan)

  return {
    startIndex,
    endIndex,
    offsetY: startIndex * itemHeight,
    totalHeight,
    visibleCount: Math.max(0, endIndex - startIndex),
  }
}

export interface VirtualListProps<T> {
  items: readonly T[]
  itemHeight: number
  height?: number
  overscan?: number
  renderItem: (item: T, index: number) => JSX.Element
  empty?: JSX.Element
  class?: string
  ariaLabel?: string
  onScroll?: (scrollTop: number) => void
}

interface SlicedRow<T> {
  item: T
  index: number
}

/** 面向大列表、记录与榜单的通用虚拟滚动组件，仅渲染可视切片且零内联样式。 */
export function VirtualList<T>(props: VirtualListProps<T>): JSX.Element {
  let viewportRef: HTMLDivElement | undefined
  let spacerRef: HTMLDivElement | undefined
  let trackRef: HTMLDivElement | undefined

  const [scrollTop, setScrollTop] = createSignal(0)
  const [measuredHeight, setMeasuredHeight] = createSignal(320)

  onSettled(() => {
    const el = viewportRef
    if (!el) return
    if (props.height === undefined && el.clientHeight > 0) {
      setMeasuredHeight(el.clientHeight)
    }
    if (typeof ResizeObserver !== 'undefined') {
      const observer = new ResizeObserver((entries) => {
        const entry = entries[0]
        const nextHeight = entry ? entry.contentRect.height : el.clientHeight
        if (props.height === undefined && nextHeight > 0) {
          setMeasuredHeight(nextHeight)
        }
      })
      observer.observe(el)
      return () => observer.disconnect()
    }
  })

  const viewportHeight = createMemo(() => props.height ?? measuredHeight())

  const windowState = createMemo(() =>
    calculateVirtualWindow({
      itemCount: props.items.length,
      itemHeight: props.itemHeight,
      viewportHeight: viewportHeight(),
      scrollTop: scrollTop(),
      overscan: props.overscan ?? 3,
    }),
  )

  const visibleRows = createMemo<readonly SlicedRow<T>[]>(() => {
    const { startIndex, endIndex } = windowState()
    const rows: SlicedRow<T>[] = []
    for (let index = startIndex; index < endIndex; index += 1) {
      const item = props.items[index]
      if (item !== undefined) {
        rows.push({ item, index })
      }
    }
    return rows
  })

  createEffect(
    () => ({
      state: windowState(),
      height: props.height,
      itemHeight: props.itemHeight,
    }),
    ({ state, height, itemHeight }) => {
      if (viewportRef && height !== undefined) {
        viewportRef.style.setProperty('--kxed-vl-viewport-height', `${height}px`)
      }
      if (spacerRef) {
        spacerRef.style.setProperty('--kxed-vl-total-height', `${state.totalHeight}px`)
      }
      if (trackRef) {
        trackRef.style.setProperty('--kxed-vl-offset-y', `${state.offsetY}px`)
        trackRef.style.setProperty('--kxed-vl-item-height', `${itemHeight}px`)
      }
    },
  )

  const handleScroll: JSX.EventHandler<HTMLDivElement, Event> = (event) => {
    const nextTop = event.currentTarget.scrollTop
    setScrollTop(nextTop)
    props.onScroll?.(nextTop)
  }

  return (
    <div
      ref={(el) => {
        viewportRef = el
      }}
      class={props.class ? `kxed-virtual-list ${props.class}` : 'kxed-virtual-list'}
      role="list"
      aria-label={props.ariaLabel}
      onScroll={handleScroll}
    >
      <Show
        when={props.items.length > 0}
        fallback={<div class="kxed-virtual-list-empty">{props.empty ?? '暂无记录'}</div>}
      >
        <div
          ref={(el) => {
            spacerRef = el
          }}
          class="kxed-virtual-list-spacer"
        >
          <div
            ref={(el) => {
              trackRef = el
            }}
            class="kxed-virtual-list-track"
          >
            <For each={visibleRows()}>
              {(row) => (
                <div class="kxed-virtual-list-item" role="listitem" data-index={row.index}>
                  {props.renderItem(row.item, row.index)}
                </div>
              )}
            </For>
          </div>
        </div>
      </Show>
    </div>
  )
}
