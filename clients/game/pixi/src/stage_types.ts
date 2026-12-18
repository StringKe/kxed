import type { ApplicationOptions, Container, DestroyOptions } from 'pixi.js'
import type { MasterClock } from '@kxed/game-core'
import type { GsapClockDriver, RendererProbeInput } from './stage_probe.js'

export interface SpineUpdatable {
  autoUpdate: boolean
  update(dt: number): void
}

export interface PixiRendererLike {
  type?: number
  resolution: number
  width: number
  height: number
  resize(width: number, height: number, resolution?: number): void
}

export interface PixiApplicationLike {
  readonly stage: Container
  readonly renderer: PixiRendererLike
  init(options?: Partial<ApplicationOptions>): Promise<void>
  render(): void
  destroy(rendererDestroyOptions?: boolean | { removeView?: boolean }, options?: DestroyOptions): void
}

export type StageFrameHook = (dt: number, elapsed: number) => void

export interface QualityResolutionMap {
  high: number
  medium: number
  low: number
}

export interface PixiStageManagerOptions {
  clock: MasterClock
  app?: PixiApplicationLike
  appFactory?: () => PixiApplicationLike
  gsapDriver?: GsapClockDriver
  maxResolution?: number
  devicePixelRatio?: number
  qualityResolutionMap?: Partial<QualityResolutionMap>
  applicationOptions?: Partial<ApplicationOptions>
  probeOptions?: RendererProbeInput
}
