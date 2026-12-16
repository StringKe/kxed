import { createRoot, createStore, flush, type Store, type StoreSetter } from 'solid-js'
import { createDocumentVisibilitySource, type PlatformAdapter, type VisibilitySource } from '@kxed/solid'

export type AudioTrack = 'bgm' | 'sfx' | 'voice'

export type AudioUnlockState = 'locked' | 'unlocking' | 'unlocked'

export interface TrackState {
  volume: number
  muted: boolean
}

export interface AudioStoreState {
  masterVolume: number
  masterMuted: boolean
  hostMuted: boolean
  suspendedByVisibility: boolean
  unlockState: AudioUnlockState
  tracks: Record<AudioTrack, TrackState>
}

export interface PlayOptions {
  track?: AudioTrack
  loop?: boolean
  volume?: number
  rate?: number
}

export interface AudioPlayRequest {
  track: AudioTrack
  volume: number
  loop: boolean
  rate: number
}

export interface AudioBackendAdapter {
  unlock?(): void | boolean | Promise<void | boolean>
  play(id: string, request: AudioPlayRequest): void | string
  stop?(idOrHandle: string): void
  stopTrack?(track: AudioTrack): void
  setTrackGain?(track: AudioTrack, gain: number): void
  setMasterGain?(gain: number): void
  suspend?(): void
  resume?(): void
}

export interface AudioControllerOptions {
  backend?: AudioBackendAdapter
  platform?: Pick<PlatformAdapter, 'visibility'>
  visibility?: VisibilitySource
  autoSuspendOnHidden?: boolean
  initialMasterVolume?: number
  initialTracks?: Partial<Record<AudioTrack, Partial<TrackState>>>
}

export interface GestureUnlockTarget {
  addEventListener(type: string, listener: () => void, options?: { passive?: boolean }): void
  removeEventListener(type: string, listener: () => void): void
}

const ALL_TRACKS: readonly AudioTrack[] = ['bgm', 'sfx', 'voice']
const GESTURE_EVENTS = ['pointerdown', 'touchstart', 'touchend', 'click', 'keydown'] as const

function clampVolume(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.min(1, Math.max(0, value))
}

/** 通用分轨音控器：管理 bgm/sfx/voice 三轨状态、首次手势解锁与订阅 @kxed/solid 切后台静音恢复。 */
export class AudioController {
  private readonly backend?: AudioBackendAdapter
  private readonly setState: StoreSetter<AudioStoreState>
  private readonly disposeRoot: () => void
  private readonly unsubVisibility: () => void
  private unlockPromise: Promise<boolean> | null = null
  private disposed = false

  readonly state: Store<AudioStoreState>

  constructor(options: AudioControllerOptions = {}) {
    this.backend = options.backend
    const visibility = options.visibility ?? options.platform?.visibility ?? createDocumentVisibilitySource()
    const autoSuspend = options.autoSuspendOnHidden ?? true

    let disposeFn = () => {}
    const storePair = createRoot((dispose) => {
      disposeFn = dispose
      return createStore<AudioStoreState>({
        masterVolume: clampVolume(options.initialMasterVolume ?? 1),
        masterMuted: false,
        hostMuted: false,
        suspendedByVisibility: autoSuspend ? visibility.isHidden() : false,
        unlockState: 'locked',
        tracks: {
          bgm: {
            volume: clampVolume(options.initialTracks?.bgm?.volume ?? 1),
            muted: options.initialTracks?.bgm?.muted ?? false,
          },
          sfx: {
            volume: clampVolume(options.initialTracks?.sfx?.volume ?? 1),
            muted: options.initialTracks?.sfx?.muted ?? false,
          },
          voice: {
            volume: clampVolume(options.initialTracks?.voice?.volume ?? 1),
            muted: options.initialTracks?.voice?.muted ?? false,
          },
        },
      })
    })

    this.disposeRoot = disposeFn
    this.state = storePair[0]
    this.setState = storePair[1]

    this.unsubVisibility = autoSuspend
      ? visibility.subscribe((hidden) => this.handleVisibilityChange(hidden))
      : () => {}

    this.syncBackendGains()
  }

  getEffectiveGain(track: AudioTrack): number {
    if (this.state.hostMuted || this.state.suspendedByVisibility || this.state.masterMuted) return 0
    const trackState = this.state.tracks[track]
    if (trackState.muted) return 0
    return clampVolume(this.state.masterVolume * trackState.volume)
  }

  /** 宿主全局静音覆盖开关：优先级高于游戏内 masterMuted 与分轨开关。 */
  setHostMuted(muted: boolean): void {
    flush(() => {
      this.setState((s) => {
        s.hostMuted = muted
      })
    })
    this.syncBackendGains()
  }

  setMasterVolume(volume: number): void {
    const next = clampVolume(volume)
    flush(() => {
      this.setState((s) => {
        s.masterVolume = next
      })
    })
    this.syncBackendGains()
  }

  setMasterMuted(muted: boolean): void {
    flush(() => {
      this.setState((s) => {
        s.masterMuted = muted
      })
    })
    this.syncBackendGains()
  }

  setTrackVolume(track: AudioTrack, volume: number): void {
    const next = clampVolume(volume)
    flush(() => {
      this.setState((s) => {
        s.tracks[track].volume = next
      })
    })
    this.syncTrackGain(track)
  }

  setTrackMuted(track: AudioTrack, muted: boolean): void {
    flush(() => {
      this.setState((s) => {
        s.tracks[track].muted = muted
      })
    })
    this.syncTrackGain(track)
  }

  /** 在首次用户手势回调中触发音频上下文解锁，幂等处理并发调用。 */
  async unlock(): Promise<boolean> {
    if (this.state.unlockState === 'unlocked') return true
    if (this.unlockPromise) return this.unlockPromise

    flush(() => {
      this.setState((s) => {
        s.unlockState = 'unlocking'
      })
    })
    this.unlockPromise = (async () => {
      try {
        const result = await this.backend?.unlock?.()
        const ok = result !== false
        if (!this.disposed) {
          flush(() => {
            this.setState((s) => {
              s.unlockState = ok ? 'unlocked' : 'locked'
            })
          })
        }
        return ok
      } catch {
        if (!this.disposed) {
          flush(() => {
            this.setState((s) => {
              s.unlockState = 'locked'
            })
          })
        }
        return false
      } finally {
        this.unlockPromise = null
      }
    })()

    return this.unlockPromise
  }

  /** 绑定浏览器首次交互事件以自动解锁音频上下文，解锁成功后立即卸载监听器。 */
  bindGestureUnlock(target?: GestureUnlockTarget): () => void {
    const host = target ?? (typeof window !== 'undefined' ? (window as unknown as GestureUnlockTarget) : undefined)
    if (!host) return () => {}

    const cleanup = () => {
      for (const eventName of GESTURE_EVENTS) {
        host.removeEventListener(eventName, onGesture)
      }
    }

    const onGesture = () => {
      void this.unlock().then((ok) => {
        if (ok) cleanup()
      })
    }

    for (const eventName of GESTURE_EVENTS) {
      host.addEventListener(eventName, onGesture, { passive: true })
    }
    return cleanup
  }

  play(id: string, options: PlayOptions = {}): void | string {
    const track = options.track ?? 'sfx'
    const baseGain = this.getEffectiveGain(track)
    const volume = clampVolume(baseGain * clampVolume(options.volume ?? 1))
    const loop = options.loop ?? track === 'bgm'
    const rate = options.rate ?? 1
    return this.backend?.play(id, { track, volume, loop, rate })
  }

  stop(idOrHandle: string): void {
    this.backend?.stop?.(idOrHandle)
  }

  stopTrack(track: AudioTrack): void {
    this.backend?.stopTrack?.(track)
  }

  handleVisibilityChange(hidden: boolean): void {
    if (this.state.suspendedByVisibility === hidden) return
    flush(() => {
      this.setState((s) => {
        s.suspendedByVisibility = hidden
      })
    })
    if (hidden) {
      this.backend?.suspend?.()
    } else {
      this.backend?.resume?.()
    }
    this.syncBackendGains()
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.unsubVisibility()
    this.disposeRoot()
  }

  private syncBackendGains(): void {
    const masterGain = this.state.hostMuted || this.state.suspendedByVisibility || this.state.masterMuted
      ? 0
      : this.state.masterVolume
    this.backend?.setMasterGain?.(masterGain)
    for (const track of ALL_TRACKS) {
      this.syncTrackGain(track)
    }
  }

  private syncTrackGain(track: AudioTrack): void {
    this.backend?.setTrackGain?.(track, this.getEffectiveGain(track))
  }
}

export function createAudioController(options?: AudioControllerOptions): AudioController {
  return new AudioController(options)
}
