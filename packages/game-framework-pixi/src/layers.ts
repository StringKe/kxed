import { Container, type ContainerChild, type DestroyOptions } from 'pixi.js'

export const LAYER_NAMES = ['bg', 'board', 'fx', 'hud', 'modal', 'toast'] as const

export type LayerName = (typeof LAYER_NAMES)[number]

export interface LayerManagerOptions {
  root?: Container
  ownsRoot?: boolean
}

/** 固定层级树管理器：按 bg -> board -> fx -> hud -> modal -> toast 顺序挂载，禁止散写 zIndex。 */
export class LayerManager {
  readonly root: Container
  private readonly ownsRoot: boolean
  private readonly layers: Record<LayerName, Container>
  private destroyed = false

  constructor(options: LayerManagerOptions = {}) {
    this.root = options.root ?? new Container()
    this.ownsRoot = options.ownsRoot ?? options.root === undefined
    this.root.sortableChildren = false

    const map = {} as Record<LayerName, Container>
    for (const name of LAYER_NAMES) {
      const layer = new Container()
      layer.label = name
      layer.sortableChildren = false
      this.root.addChild(layer)
      map[name] = layer
    }
    this.layers = map
  }

  get(name: LayerName): Container {
    return this.layers[name]
  }

  add<T extends ContainerChild>(name: LayerName, child: T): T {
    this.layers[name].addChild(child)
    return child
  }

  remove<T extends ContainerChild>(name: LayerName, child: T): T {
    this.layers[name].removeChild(child)
    return child
  }

  clear(name: LayerName, destroyChildren = false): void {
    const layer = this.layers[name]
    const removed = layer.removeChildren()
    if (destroyChildren) {
      for (const child of removed) {
        child.destroy({ children: true })
      }
    }
  }

  clearAll(destroyChildren = false): void {
    for (const name of LAYER_NAMES) {
      this.clear(name, destroyChildren)
    }
  }

  setVisible(name: LayerName, visible: boolean): void {
    this.layers[name].visible = visible
  }

  destroy(options?: DestroyOptions): void {
    if (this.destroyed) return
    this.destroyed = true
    if (this.ownsRoot) {
      this.root.destroy(options ?? { children: true })
      return
    }
    for (const name of LAYER_NAMES) {
      const layer = this.layers[name]
      layer.removeFromParent()
      layer.destroy(options ?? { children: true })
    }
  }
}

export function createLayerManager(options?: LayerManagerOptions): LayerManager {
  return new LayerManager(options)
}
