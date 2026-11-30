import { gsap } from 'gsap'
import { BitmapText, type TextOptions } from 'pixi.js'
import { Money, type CurrencyFormatOptions } from '@stringke/game-framework-core'
import type { TimelineController } from './timeline.js'

export interface BitmapTextLike {
  text: string
  destroy?(options?: unknown): void
}

export type RollingValue = number | bigint | Money

export interface RollingNumberOptions {
  target?: BitmapTextLike
  bitmapTextOptions?: TextOptions
  initialValue?: RollingValue
  currencyFormat?: CurrencyFormatOptions
  formatter?: (value: RollingValue) => string
  timelineController?: TimelineController
}

export interface RollToOptions {
  duration?: number
  ease?: string
  onUpdate?: (formatted: string) => void
}

function defaultIntegerFormat(value: number | bigint): string {
  return value.toString()
}

function toNumericMinor(value: RollingValue): number {
  if (value instanceof Money) return Number(value.amount)
  if (typeof value === 'bigint') return Number(value)
  return value
}

/** 基于 BitmapText 与 GSAP 的高性能数值滚动组件，支持 Money 与整数格式及一键收口终态。 */
export class RollingNumber {
  readonly view: BitmapTextLike
  private readonly ownsView: boolean
  private readonly currencyFormat?: CurrencyFormatOptions
  private readonly customFormatter?: (value: RollingValue) => string
  private readonly timelineController?: TimelineController

  private currentValue: RollingValue
  private activeTimeline: gsap.core.Timeline | null = null
  private activeResolve: (() => void) | null = null
  private destroyed = false

  constructor(options: RollingNumberOptions = {}) {
    if (options.target) {
      this.view = options.target
      this.ownsView = false
    } else {
      this.view = new BitmapText({
        text: '',
        ...options.bitmapTextOptions,
      })
      this.ownsView = true
    }

    this.currencyFormat = options.currencyFormat
    this.customFormatter = options.formatter
    this.timelineController = options.timelineController
    this.currentValue = options.initialValue ?? 0
    this.renderValue(this.currentValue)
  }

  get value(): RollingValue {
    return this.currentValue
  }

  setImmediate(target: RollingValue): void {
    if (this.destroyed) return
    this.cancelActive()
    this.currentValue = target
    this.renderValue(target)
  }

  rollTo(target: RollingValue, options: RollToOptions = {}): Promise<void> {
    if (this.destroyed) return Promise.resolve()
    this.cancelActive()

    const duration = Math.max(0, options.duration ?? 0.5)
    if (duration === 0) {
      this.currentValue = target
      const text = this.renderValue(target)
      options.onUpdate?.(text)
      return Promise.resolve()
    }

    const fromNum = toNumericMinor(this.currentValue)
    const toNum = toNumericMinor(target)
    const state = { raw: fromNum }

    return new Promise<void>((resolve) => {
      this.activeResolve = resolve

      const finalize = () => {
        this.currentValue = target
        const text = this.renderValue(target)
        options.onUpdate?.(text)
        this.activeTimeline = null
        const done = this.activeResolve
        this.activeResolve = null
        done?.()
      }

      const tl = this.timelineController
        ? this.timelineController.create({ onComplete: finalize })
        : gsap.timeline({ onComplete: finalize })

      this.activeTimeline = tl
      tl.to(state, {
        raw: toNum,
        duration,
        ease: options.ease ?? 'power2.out',
        onUpdate: () => {
          const stepped = this.buildInterpolated(target, state.raw)
          this.currentValue = stepped
          const text = this.renderValue(stepped)
          options.onUpdate?.(text)
        },
      })
    })
  }

  /** 立即将进行中的滚动动画收口到终态值。 */
  skip(): void {
    if (!this.activeTimeline) return
    this.activeTimeline.progress(1, false)
  }

  destroy(): void {
    if (this.destroyed) return
    this.destroyed = true
    this.cancelActive()
    if (this.ownsView) {
      this.view.destroy?.()
    }
  }

  private cancelActive(): void {
    if (this.activeTimeline) {
      this.timelineController?.remove(this.activeTimeline)
      this.activeTimeline.kill()
      this.activeTimeline = null
    }
    if (this.activeResolve) {
      const done = this.activeResolve
      this.activeResolve = null
      done()
    }
  }

  private buildInterpolated(target: RollingValue, raw: number): RollingValue {
    const rounded = Math.round(raw)
    if (target instanceof Money) {
      return Money.fromMinor(BigInt(rounded), target.currency, target.decimals)
    }
    if (typeof target === 'bigint') {
      return BigInt(rounded)
    }
    return rounded
  }

  private renderValue(value: RollingValue): string {
    const formatted = this.formatValue(value)
    this.view.text = formatted
    return formatted
  }

  private formatValue(value: RollingValue): string {
    if (this.customFormatter) {
      return this.customFormatter(value)
    }
    if (value instanceof Money) {
      return value.format(this.currencyFormat)
    }
    return defaultIntegerFormat(value)
  }
}

export function createRollingNumber(options?: RollingNumberOptions): RollingNumber {
  return new RollingNumber(options)
}
