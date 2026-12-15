import { createSignal, flush, onSettled } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { ClientOnly } from '@kxed/solid'

export type PixiStageMode = 'fullscreen' | 'embedded'

export interface PixiStageSize {
  width: number
  height: number
  dpr: number
}

export interface PixiStageHandle {
  canvas?: HTMLCanvasElement
  resize?: (width: number, height: number, dpr: number) => void
  destroy: () => void | Promise<void>
}

export type PixiStageMountFn = (
  container: HTMLElement,
  initialSize: PixiStageSize,
) => PixiStageHandle | Promise<PixiStageHandle>

/** 与具体渲染库解耦的舞台适配器契约，允许纯 WebUI 项目零冗余打包 PixiJS。 */
export interface PixiStageAdapter {
  mount: PixiStageMountFn
}

export interface PixiStageProps {
  adapter: PixiStageAdapter | PixiStageMountFn
  mode?: PixiStageMode
  maxDpr?: number
  ssrSafe?: boolean
  fallback?: JSX.Element
  remountOnContextRestore?: boolean
  class?: string
  ariaLabel?: string
  onReady?: (handle: PixiStageHandle) => void
  onResize?: (size: PixiStageSize) => void
  onContextLost?: (event: Event) => void
  onContextRestored?: (event: Event) => void
  onError?: (error: unknown) => void
  children?: JSX.Element
}

export function createPixiStageAdapter(mount: PixiStageMountFn): PixiStageAdapter {
  return { mount }
}

/** 计算舞台逻辑尺寸与受上限约束的像素比，避免高分屏过度分配 GPU 帧缓冲。 */
export function computeStageSize(
  rect: { width: number; height: number },
  devicePixelRatio = 1,
  maxDpr = 2,
): PixiStageSize {
  const safeMaxDpr = Number.isFinite(maxDpr) && maxDpr > 0 ? maxDpr : 2
  const rawDpr = Number.isFinite(devicePixelRatio) && devicePixelRatio > 0 ? devicePixelRatio : 1
  return {
    width: Math.max(0, Math.round(rect.width)),
    height: Math.max(0, Math.round(rect.height)),
    dpr: Math.min(rawDpr, safeMaxDpr),
  }
}

function resolveMountFn(adapter: PixiStageAdapter | PixiStageMountFn): PixiStageMountFn {
  return typeof adapter === 'function' ? adapter : adapter.mount
}

function readContainerSize(el: HTMLElement, maxDpr: number): PixiStageSize {
  const rect = el.getBoundingClientRect()
  const width = rect.width || el.clientWidth
  const height = rect.height || el.clientHeight
  const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
  return computeStageSize({ width, height }, dpr, maxDpr)
}

function PixiStageSurface(props: PixiStageProps): JSX.Element {
  let hostRef: HTMLDivElement | undefined
  const [contextLost, setContextLost] = createSignal(false)

  onSettled(() => {
    const container = hostRef
    if (!container) return

    let disposed = false
    let activeHandle: PixiStageHandle | undefined
    let mountedCanvas: HTMLCanvasElement | undefined
    let lastSize: PixiStageSize | undefined
    let observer: ResizeObserver | undefined
    let detachCanvasListeners: (() => void) | undefined

    const maxDpr = () => props.maxDpr ?? 2

    const destroyHandle = (handle: PixiStageHandle) => {
      detachCanvasListeners?.()
      detachCanvasListeners = undefined
      try {
        void Promise.resolve(handle.destroy()).catch((err) => props.onError?.(err))
      } catch (err) {
        props.onError?.(err)
      }
      if (mountedCanvas && mountedCanvas.parentNode === container) {
        container.removeChild(mountedCanvas)
      }
      mountedCanvas = undefined
    }

    const applyResize = (size: PixiStageSize) => {
      if (disposed || !activeHandle) return
      if (size.width <= 0 || size.height <= 0) return
      if (
        lastSize &&
        lastSize.width === size.width &&
        lastSize.height === size.height &&
        lastSize.dpr === size.dpr
      ) {
        return
      }
      lastSize = size
      activeHandle.resize?.(size.width, size.height, size.dpr)
      props.onResize?.(size)
    }

    const mountStage = () => {
      if (disposed) return
      const initialSize = readContainerSize(container, maxDpr())
      lastSize = initialSize

      const mountFn = resolveMountFn(props.adapter)
      let mountPromise: Promise<PixiStageHandle>
      try {
        mountPromise = Promise.resolve(mountFn(container, initialSize))
      } catch (error) {
        props.onError?.(error)
        return
      }

      mountPromise
        .then((handle) => {
          if (disposed) {
            destroyHandle(handle)
            return
          }
          activeHandle = handle
          if (handle.canvas) {
            const canvas = handle.canvas
            canvas.classList.add('gfw-stage-canvas')
            if (!container.contains(canvas)) {
              container.insertBefore(canvas, container.firstChild)
            }
            mountedCanvas = canvas

            const onLost = (event: Event) => {
              event.preventDefault?.()
              flush(() => {
                setContextLost(true)
              })
              props.onContextLost?.(event)
            }
            const onRestored = (event: Event) => {
              flush(() => {
                setContextLost(false)
              })
              props.onContextRestored?.(event)
              if (props.remountOnContextRestore && activeHandle) {
                const old = activeHandle
                activeHandle = undefined
                destroyHandle(old)
                mountStage()
              }
            }
            canvas.addEventListener('webglcontextlost', onLost)
            canvas.addEventListener('webglcontextrestored', onRestored)
            detachCanvasListeners = () => {
              canvas.removeEventListener('webglcontextlost', onLost)
              canvas.removeEventListener('webglcontextrestored', onRestored)
            }
          }
          props.onReady?.(handle)

          if (!observer && typeof ResizeObserver !== 'undefined') {
            observer = new ResizeObserver((entries) => {
              const entry = entries[0]
              const rect = entry ? entry.contentRect : container.getBoundingClientRect()
              const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
              applyResize(computeStageSize(rect, dpr, maxDpr()))
            })
            observer.observe(container)
          }
        })
        .catch((error) => {
          if (!disposed) {
            props.onError?.(error)
          }
        })
    }

    mountStage()

    return () => {
      disposed = true
      observer?.disconnect()
      observer = undefined
      if (activeHandle) {
        const handle = activeHandle
        activeHandle = undefined
        destroyHandle(handle)
      } else {
        detachCanvasListeners?.()
        detachCanvasListeners = undefined
      }
    }
  })

  const rootClass = () => {
    const mode = props.mode ?? 'fullscreen'
    const base = `gfw-stage gfw-stage--${mode}`
    return props.class ? `${base} ${props.class}` : base
  }

  return (
    <div
      ref={hostRef}
      class={rootClass()}
      data-stage-mode={props.mode ?? 'fullscreen'}
      data-context-lost={contextLost() ? 'true' : 'false'}
      role={props.ariaLabel ? 'region' : undefined}
      aria-label={props.ariaLabel}
    >
      {props.children ? <div class="gfw-stage-overlay">{props.children}</div> : null}
    </div>
  )
}

/** SolidJS 与 PixiJS/Spine 画布的生命周期桥接组件，兼容 <ClientOnly> SSR、webglcontextlost 恢复与 ResizeObserver。 */
export function PixiStage(props: PixiStageProps): JSX.Element {
  if (props.ssrSafe === false) {
    return <PixiStageSurface {...props} />
  }
  return (
    <ClientOnly fallback={props.fallback}>
      {() => <PixiStageSurface {...props} />}
    </ClientOnly>
  )
}
