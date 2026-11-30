import { describe, expect, it, vi } from 'vitest'
import { render } from 'solid-js/web'
import { PixiStage, computeStageSize, createPixiStageAdapter } from '../src/pixi_stage'

describe('computeStageSize', () => {
  it('对逻辑尺寸取整并限制最大像素比', () => {
    expect(computeStageSize({ width: 800.4, height: 600.6 }, 3, 2)).toEqual({
      width: 800,
      height: 601,
      dpr: 2,
    })
  })
})

describe('PixiStage', () => {
  it('挂载画布、响应 ResizeObserver 并在卸载时销毁上下文', async () => {
    let resizeCallback: ResizeObserverCallback | undefined
    const disconnect = vi.fn()
    class FakeResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        resizeCallback = cb
      }
      observe() {}
      unobserve() {}
      disconnect() {
        disconnect()
      }
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)

    try {
      const host = document.createElement('div')
      document.body.appendChild(host)

      const canvas = document.createElement('canvas')
      const resize = vi.fn()
      const destroy = vi.fn()
      const onReady = vi.fn()
      const onResize = vi.fn()

      const adapter = createPixiStageAdapter(() => ({
        canvas,
        resize,
        destroy,
      }))

      const dispose = render(
        () => (
          <PixiStage
            mode="embedded"
            adapter={adapter}
            onReady={onReady}
            onResize={onResize}
            ariaLabel="局部动画舞台"
          />
        ),
        host,
      )

      await Promise.resolve()
      await Promise.resolve()

      const stage = host.querySelector('.gfw-stage') as HTMLElement
      expect(stage.getAttribute('data-stage-mode')).toBe('embedded')
      expect(stage.contains(canvas)).toBe(true)
      expect(onReady).toHaveBeenCalledTimes(1)

      resizeCallback?.(
        [{ contentRect: { width: 640, height: 360 } } as ResizeObserverEntry],
        {} as ResizeObserver,
      )
      expect(resize).toHaveBeenCalledWith(640, 360, 1)
      expect(onResize).toHaveBeenCalledWith({ width: 640, height: 360, dpr: 1 })

      dispose()
      expect(disconnect).toHaveBeenCalledTimes(1)
      expect(destroy).toHaveBeenCalledTimes(1)
      expect(stage.contains(canvas)).toBe(false)

      host.remove()
    } finally {
      vi.unstubAllGlobals()
    }
  })

  it('异步挂载完成前组件已卸载时自动销毁句柄', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    let resolveMount!: (handle: { destroy: () => void }) => void
    const destroy = vi.fn()
    const adapter = createPixiStageAdapter(
      () =>
        new Promise((resolve) => {
          resolveMount = resolve
        }),
    )

    const dispose = render(() => <PixiStage adapter={adapter} />, host)
    dispose()

    resolveMount({ destroy })
    await Promise.resolve()
    await Promise.resolve()

    expect(destroy).toHaveBeenCalledTimes(1)
    host.remove()
  })
})
