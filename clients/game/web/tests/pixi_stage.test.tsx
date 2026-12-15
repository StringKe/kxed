import { describe, expect, it, vi } from 'vitest'
import { render } from '@solidjs/web'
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
  it('兼容 <ClientOnly> 挂载画布、响应 ResizeObserver、处理 webglcontextlost 恢复并卸载销毁上下文', async () => {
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
    const origDpr = window.devicePixelRatio
    Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: 3 })

    try {
      const host = document.createElement('div')
      document.body.appendChild(host)

      const canvas = document.createElement('canvas')
      const resize = vi.fn()
      const destroy = vi.fn()
      const onReady = vi.fn()
      const onResize = vi.fn()
      const onContextLost = vi.fn()
      const onContextRestored = vi.fn()

      const adapter = createPixiStageAdapter(() => ({
        canvas,
        resize,
        destroy,
      }))

      const dispose = render(
        () => (
          <PixiStage
            mode="embedded"
            maxDpr={2}
            adapter={adapter}
            remountOnContextRestore
            onReady={onReady}
            onResize={onResize}
            onContextLost={onContextLost}
            onContextRestored={onContextRestored}
            ariaLabel="局部动画舞台"
          />
        ),
        host,
      )

      await Promise.resolve()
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
      expect(resize).toHaveBeenCalledWith(640, 360, 2)
      expect(onResize).toHaveBeenCalledWith({ width: 640, height: 360, dpr: 2 })

      // 验证 webglcontextlost 阻止默认失败行为并在恢复时重建
      const lostEvent = new Event('webglcontextlost', { cancelable: true })
      canvas.dispatchEvent(lostEvent)
      expect(lostEvent.defaultPrevented).toBe(true)
      expect(stage.getAttribute('data-context-lost')).toBe('true')
      expect(onContextLost).toHaveBeenCalledTimes(1)

      const restoredEvent = new Event('webglcontextrestored')
      canvas.dispatchEvent(restoredEvent)
      expect(stage.getAttribute('data-context-lost')).toBe('false')
      expect(onContextRestored).toHaveBeenCalledTimes(1)
      await Promise.resolve()
      await Promise.resolve()
      expect(destroy).toHaveBeenCalledTimes(1)
      expect(onReady).toHaveBeenCalledTimes(2)

      dispose()
      expect(disconnect).toHaveBeenCalledTimes(1)
      expect(destroy).toHaveBeenCalledTimes(2)
      expect(stage.contains(canvas)).toBe(false)

      host.remove()
    } finally {
      Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: origDpr })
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
