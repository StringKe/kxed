import { createRoot, createSignal, flush, type Accessor } from 'solid-js'
import type { SafeAreaInsets } from '@kxed/solid'

export type ViewportOrientation = 'portrait' | 'landscape'
export type ViewportOrientationMode = 'auto' | ViewportOrientation
export type ViewportFitMode = 'contain' | 'cover'

export interface DesignResolution {
  width: number
  height: number
}

export interface ViewportPoint {
  x: number
  y: number
}

export interface ViewportTransformTarget {
  position: { set(x: number, y?: number): void }
  scale: { set(x: number, y?: number): void }
}

export interface ViewportInput {
  screenWidth: number
  screenHeight: number
  safeArea?: Partial<SafeAreaInsets>
  portrait?: DesignResolution
  landscape?: DesignResolution
  orientationMode?: ViewportOrientationMode
  fitMode?: ViewportFitMode
}

export interface ViewportLayout {
  orientation: ViewportOrientation
  screenWidth: number
  screenHeight: number
  safeArea: SafeAreaInsets
  safeWidth: number
  safeHeight: number
  designWidth: number
  designHeight: number
  scale: number
  offsetX: number
  offsetY: number
  contentWidth: number
  contentHeight: number
}

export interface ViewportAdapterOptions {
  portrait?: DesignResolution
  landscape?: DesignResolution
  orientationMode?: ViewportOrientationMode
  fitMode?: ViewportFitMode
  initialWidth?: number
  initialHeight?: number
  initialSafeArea?: Partial<SafeAreaInsets>
}

export const DEFAULT_PORTRAIT_RESOLUTION: DesignResolution = { width: 1080, height: 1920 }
export const DEFAULT_LANDSCAPE_RESOLUTION: DesignResolution = { width: 1920, height: 1080 }

const ZERO_SAFE_AREA: SafeAreaInsets = { top: 0, right: 0, bottom: 0, left: 0 }

function normalizeSafeArea(insets?: Partial<SafeAreaInsets>): SafeAreaInsets {
  return {
    top: Math.max(0, insets?.top ?? ZERO_SAFE_AREA.top),
    right: Math.max(0, insets?.right ?? ZERO_SAFE_AREA.right),
    bottom: Math.max(0, insets?.bottom ?? ZERO_SAFE_AREA.bottom),
    left: Math.max(0, insets?.left ?? ZERO_SAFE_AREA.left),
  }
}

/** 计算给定屏幕尺寸、安全区与设计分辨率下的等比缩放与居中布局。 */
export function computeViewportLayout(input: ViewportInput): ViewportLayout {
  const screenWidth = Math.max(1, input.screenWidth)
  const screenHeight = Math.max(1, input.screenHeight)
  const safeArea = normalizeSafeArea(input.safeArea)
  const safeWidth = Math.max(1, screenWidth - safeArea.left - safeArea.right)
  const safeHeight = Math.max(1, screenHeight - safeArea.top - safeArea.bottom)

  const portrait = input.portrait ?? DEFAULT_PORTRAIT_RESOLUTION
  const landscape = input.landscape ?? DEFAULT_LANDSCAPE_RESOLUTION
  const mode = input.orientationMode ?? 'auto'
  const orientation: ViewportOrientation =
    mode === 'auto' ? (safeWidth >= safeHeight ? 'landscape' : 'portrait') : mode

  const design = orientation === 'landscape' ? landscape : portrait
  const designWidth = Math.max(1, design.width)
  const designHeight = Math.max(1, design.height)

  const scaleX = safeWidth / designWidth
  const scaleY = safeHeight / designHeight
  const fitMode = input.fitMode ?? 'contain'
  const scale = fitMode === 'cover' ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY)

  const contentWidth = designWidth * scale
  const contentHeight = designHeight * scale
  const offsetX = safeArea.left + (safeWidth - contentWidth) / 2
  const offsetY = safeArea.top + (safeHeight - contentHeight) / 2

  return {
    orientation,
    screenWidth,
    screenHeight,
    safeArea,
    safeWidth,
    safeHeight,
    designWidth,
    designHeight,
    scale,
    offsetX,
    offsetY,
    contentWidth,
    contentHeight,
  }
}

export function screenToDesign(layout: ViewportLayout, x: number, y: number): ViewportPoint {
  return {
    x: (x - layout.offsetX) / layout.scale,
    y: (y - layout.offsetY) / layout.scale,
  }
}

export function designToScreen(layout: ViewportLayout, x: number, y: number): ViewportPoint {
  return {
    x: layout.offsetX + x * layout.scale,
    y: layout.offsetY + y * layout.scale,
  }
}

function applyTransform(target: ViewportTransformTarget, layout: ViewportLayout): void {
  target.position.set(layout.offsetX, layout.offsetY)
  target.scale.set(layout.scale, layout.scale)
}

/** 响应式视口适配器：管理横竖屏设计分辨率、安全区缩放与舞台容器对齐，同时兼容 browser 与非 browser 运行时。 */
export class ViewportAdapter {
  private readonly portrait: DesignResolution
  private readonly landscape: DesignResolution
  private readonly orientationMode: ViewportOrientationMode
  private readonly fitMode: ViewportFitMode
  private readonly disposeRoot: () => void
  private readonly signalLayout: Accessor<ViewportLayout>
  private readonly setLayout: (value: ViewportLayout) => void
  private readonly boundEntries = new Set<{ target: ViewportTransformTarget }>()
  private currentLayout: ViewportLayout
  private disposed = false

  readonly layout: Accessor<ViewportLayout>

  constructor(options: ViewportAdapterOptions = {}) {
    this.portrait = options.portrait ?? DEFAULT_PORTRAIT_RESOLUTION
    this.landscape = options.landscape ?? DEFAULT_LANDSCAPE_RESOLUTION
    this.orientationMode = options.orientationMode ?? 'auto'
    this.fitMode = options.fitMode ?? 'contain'

    const initialLayout = computeViewportLayout({
      screenWidth: options.initialWidth ?? this.portrait.width,
      screenHeight: options.initialHeight ?? this.portrait.height,
      safeArea: options.initialSafeArea,
      portrait: this.portrait,
      landscape: this.landscape,
      orientationMode: this.orientationMode,
      fitMode: this.fitMode,
    })

    let disposeFn = () => {}
    const state = createRoot((dispose) => {
      disposeFn = dispose
      const [layout, setLayout] = createSignal<ViewportLayout>(initialLayout)
      return { layout, setLayout }
    })

    this.disposeRoot = disposeFn
    this.currentLayout = initialLayout
    this.signalLayout = state.layout
    this.setLayout = state.setLayout
    // 读取 signal 保留 Solid 浏览器端响应式订阅，同时以实例字段兜底 solid-js 服务端/非浏览器 no-op signal。
    this.layout = () => {
      this.signalLayout()
      return this.currentLayout
    }
  }

  resize(screenWidth: number, screenHeight: number, safeArea?: Partial<SafeAreaInsets>): ViewportLayout {
    const next = computeViewportLayout({
      screenWidth,
      screenHeight,
      safeArea: safeArea ?? this.currentLayout.safeArea,
      portrait: this.portrait,
      landscape: this.landscape,
      orientationMode: this.orientationMode,
      fitMode: this.fitMode,
    })
    if (!this.disposed) {
      this.currentLayout = next
      flush(() => {
        this.setLayout(next)
      })
      for (const entry of Array.from(this.boundEntries)) {
        applyTransform(entry.target, next)
      }
    }
    return next
  }

  applyTo(target: ViewportTransformTarget): void {
    applyTransform(target, this.layout())
  }

  bindContainer(target: ViewportTransformTarget): () => void {
    if (this.disposed) return () => {}
    const entry = { target }
    this.boundEntries.add(entry)
    applyTransform(target, this.currentLayout)
    return () => {
      this.boundEntries.delete(entry)
    }
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.boundEntries.clear()
    this.disposeRoot()
  }
}

export function createViewportAdapter(options?: ViewportAdapterOptions): ViewportAdapter {
  return new ViewportAdapter(options)
}
