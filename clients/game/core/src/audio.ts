import { createRoot, createStore, flush, type Store, type StoreSetter } from 'solid-js'
import { createDocumentVisibilitySource } from '@kxed/solid'
import { GestureUnlockRegistry } from './audio_gesture.js'
import {
  ALL_TRACKS,
  clampVolume,
  createInitialAudioState,
  createTrackedAudioState,
  isPromiseLike,
  type AudioBackendAdapter,
  type AudioControllerOptions,
  type AudioStoreState,
  type AudioTrack,
  type AudioUnlockOptions,
  type AudioUnlockState,
  type GestureUnlockOptions,
  type GestureUnlockTarget,
  type PlayOptions,
} from './audio_types.js'

export { DEFAULT_POINTER_TRIGGERS } from './audio_types.js'
export type {
  AudioBackendAdapter, AudioControllerOptions, AudioPlayRequest, AudioStoreState,
  AudioTrack, AudioUnlockGesture, AudioUnlockOptions, AudioUnlockState, GestureListenerOptions,
  GesturePointerTriggers, GestureUnlockEvent, GestureUnlockOptions, GestureUnlockTarget,
  PlayOptions, PointerTriggerTiming, TrackState,
} from './audio_types.js'

/** 通用分轨音控器：管理 bgm/sfx/voice 三轨状态、手势解锁（含中断重挂）与切后台静音恢复。 */
export class AudioController {
  private readonly backend?: AudioBackendAdapter
  private readonly snapshot: AudioStoreState
  private readonly setState: StoreSetter<AudioStoreState>
  private readonly disposeRoot: () => void
  private readonly unsubVisibility: () => void
  private readonly unsubInterruption: () => void
  private readonly gestureRegistry: GestureUnlockRegistry
  private unlockPromise: Promise<boolean> | null = null
  private unlockEpoch = 0
  private abandonUnlock: (() => void) | null = null
  private resumeEpoch = 0
  private disposed = false

  readonly state: Store<AudioStoreState>

  constructor(options: AudioControllerOptions = {}) {
    this.backend = options.backend
    this.gestureRegistry = new GestureUnlockRegistry(options.gestureUnlock)
    const visibility = options.visibility ?? options.platform?.visibility ?? createDocumentVisibilitySource()
    const autoSuspend = options.autoSuspendOnHidden ?? true
    const initiallySuspended = autoSuspend ? visibility.isHidden() : false

    this.snapshot = createInitialAudioState(options, initiallySuspended)
    let disposeFn = () => {}
    const storePair = createRoot((dispose) => {
      disposeFn = dispose
      return createStore<AudioStoreState>(createInitialAudioState(options, initiallySuspended))
    })

    this.disposeRoot = disposeFn
    this.setState = storePair[1]
    this.state = createTrackedAudioState(storePair[0], this.snapshot) as Store<AudioStoreState>

    this.unsubVisibility = autoSuspend
      ? visibility.subscribe((hidden) => this.handleVisibilityChange(hidden))
      : () => {}
    this.unsubInterruption = this.backend?.subscribeInterruption?.(() => {
      this.notifyInterrupted()
    }) ?? (() => {})

    this.syncBackendGains()
  }

  getEffectiveGain(track: AudioTrack): number {
    if (this.snapshot.hostMuted || this.snapshot.suspendedByVisibility || this.snapshot.masterMuted) return 0
    const trackState = this.snapshot.tracks[track]
    if (trackState.muted) return 0
    return clampVolume(this.snapshot.masterVolume * trackState.volume)
  }

  /** 宿主全局静音覆盖开关：优先级高于游戏内 masterMuted 与分轨开关。 */
  setHostMuted(muted: boolean): void {
    if (this.disposed) return
    this.updateState((s) => {
      s.hostMuted = muted
    })
    this.syncBackendGains()
  }

  setMasterVolume(volume: number): void {
    if (this.disposed) return
    const next = clampVolume(volume)
    this.updateState((s) => {
      s.masterVolume = next
    })
    this.syncBackendGains()
  }

  setMasterMuted(muted: boolean): void {
    if (this.disposed) return
    this.updateState((s) => {
      s.masterMuted = muted
    })
    this.syncBackendGains()
  }

  setTrackVolume(track: AudioTrack, volume: number): void {
    if (this.disposed) return
    const next = clampVolume(volume)
    this.updateState((s) => {
      s.tracks[track].volume = next
    })
    this.syncTrackGain(track)
  }

  setTrackMuted(track: AudioTrack, muted: boolean): void {
    if (this.disposed) return
    this.updateState((s) => {
      s.tracks[track].muted = muted
    })
    this.syncTrackGain(track)
  }

  /** 在用户手势回调中触发音频上下文解锁；默认并发幂等复用，传 restartIfPending 时允许新手势重启挂起的旧尝试。 */
  async unlock(options?: AudioUnlockOptions): Promise<boolean> {
    if (this.disposed) return false
    if (this.snapshot.unlockState === 'unlocked') {
      if (this.backend?.isUnlocked?.() !== false) return true
      this.setUnlockState('locked')
    }
    if (this.unlockPromise) {
      const canRestart = Boolean(options?.restartIfPending)
        && this.backend?.isUnlocked?.() !== true
        && !this.gestureRegistry.isDuplicateUnlockGesture(options?.gesture)
      if (!canRestart) return this.unlockPromise
    }

    this.gestureRegistry.recordUnlockedGesture(options?.gesture)
    this.resumeEpoch += 1
    const epoch = this.bumpUnlockEpoch()
    this.unlockPromise = null
    this.setUnlockState('unlocking')

    let finished = false
    const abandoned = new Promise<false>((resolve) => (this.abandonUnlock = () => resolve(false)))
    const pending = (async () => {
      try {
        const raw = this.backend?.unlock
          ? this.backend.unlock()
          : this.backend?.resume
            ? this.backend.resume()
            : undefined
        // 后端 Promise 可能永不返回；被新手势、relock 或 dispose 取代的尝试要能结束，否则 await unlock() 的调用方永远卡住。
        const result = await Promise.race([raw, abandoned])
        const ok = this.resolveUnlockResult(result)
        if (this.disposed || this.unlockEpoch !== epoch) {
          return false
        }
        if (ok) {
          this.setUnlockState('unlocked')
          this.gestureRegistry.detachAll()
          this.gestureRegistry.resetDeduplication()
        } else {
          this.setUnlockState('locked')
          this.gestureRegistry.attachAll()
        }
        return ok
      } catch {
        if (!this.disposed && this.unlockEpoch === epoch) {
          this.setUnlockState('locked')
          this.gestureRegistry.attachAll()
        }
        return false
      } finally {
        finished = true
        if (this.unlockEpoch === epoch) {
          this.unlockPromise = null
        }
      }
    })()

    if (!finished) {
      this.unlockPromise = pending
    }
    return pending
  }

  /** 托管绑定浏览器手势解锁事件：按配置区分指针时机并做同手势去重，新手势可重启挂起解锁，dispose 时统一释放。 */
  bindGestureUnlock(target?: GestureUnlockTarget, options?: GestureUnlockOptions): () => void {
    if (this.disposed) return () => {}
    const host = target ?? (typeof window !== 'undefined' ? (window as unknown as GestureUnlockTarget) : undefined)
    if (!host) return () => {}
    return this.gestureRegistry.bind(
      host,
      (event) => {
        if (this.disposed) return
        void this.unlock(event ? { restartIfPending: true, gesture: event } : { restartIfPending: true })
      },
      this.snapshot.unlockState !== 'unlocked',
      options,
    )
  }

  /** 上报底层音频中断（如 iOS 来电、切后台被系统回收），回退至 locked 并为托管目标重挂手势监听。 */
  notifyInterrupted(): void {
    if (this.disposed) return
    this.resumeEpoch += 1
    this.relock()
  }

  play(id: string, options: PlayOptions = {}): void | string {
    if (this.disposed) return
    const track = options.track ?? 'sfx'
    const volume = clampVolume(options.volume ?? 1)
    const loop = options.loop ?? track === 'bgm'
    const rate = options.rate ?? 1
    return this.backend?.play(id, { track, volume, loop, rate })
  }

  stop(idOrHandle: string): void {
    if (this.disposed) return
    this.backend?.stop?.(idOrHandle)
  }

  stopTrack(track: AudioTrack): void {
    if (this.disposed) return
    this.backend?.stopTrack?.(track)
  }

  handleVisibilityChange(hidden: boolean): void {
    if (this.disposed) return
    if (this.snapshot.suspendedByVisibility === hidden) return
    this.updateState((s) => {
      s.suspendedByVisibility = hidden
    })
    this.resumeEpoch += 1
    this.gestureRegistry.resetDeduplication()
    if (hidden) {
      this.backend?.suspend?.()
      this.syncBackendGains()
      return
    }

    const epoch = this.resumeEpoch
    this.resumeOnForeground(epoch)
    this.syncBackendGains()
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.resumeEpoch += 1
    this.bumpUnlockEpoch()
    this.unlockPromise = null
    this.gestureRegistry.clear()
    this.unsubInterruption()
    this.unsubVisibility()
    this.disposeRoot()
  }

  private updateState(mutate: (draft: AudioStoreState) => void): void {
    mutate(this.snapshot)
    flush(() => {
      this.setState(mutate)
    })
  }

  private setUnlockState(next: AudioUnlockState): void {
    if (this.snapshot.unlockState === next) return
    this.updateState((s) => {
      s.unlockState = next
    })
  }

  private resolveUnlockResult(result: void | boolean): boolean {
    if (result === false) return false
    if (result === true) return true
    return this.backend?.isUnlocked?.() !== false
  }

  private resumeOnForeground(epoch: number): void {
    if (!this.backend?.resume) {
      if (this.snapshot.unlockState === 'unlocked' && this.backend?.isUnlocked?.() === false) {
        this.relock()
      }
      return
    }

    let raw: void | boolean | Promise<void | boolean>
    try {
      raw = this.backend.resume()
    } catch {
      return this.handleForegroundResumeFailure(epoch)
    }

    if (isPromiseLike<void | boolean>(raw)) {
      return void raw.then(
        (result) => this.settleForegroundResume(result, epoch),
        () => this.handleForegroundResumeFailure(epoch),
      )
    }

    this.settleForegroundResume(raw, epoch)
  }

  private settleForegroundResume(result: void | boolean, epoch: number): void {
    if (!this.resolveUnlockResult(result)) return this.handleForegroundResumeFailure(epoch)
    // 被中断后回到前台，resume 成功时状态仍是 locked；只认明确的已解锁信号，避免从未解锁的控制器被误提升。
    const confirmed = result === true || this.backend?.isUnlocked?.() === true
    if (!confirmed || this.disposed || this.resumeEpoch !== epoch || this.snapshot.unlockState !== 'locked') return
    this.setUnlockState('unlocked')
    this.gestureRegistry.detachAll()
    this.gestureRegistry.resetDeduplication()
  }

  private handleForegroundResumeFailure(epoch: number): void {
    if (this.disposed || this.resumeEpoch !== epoch || this.snapshot.suspendedByVisibility) return
    this.relock()
  }

  private bumpUnlockEpoch(): number {
    this.abandonUnlock?.()
    this.abandonUnlock = null
    return ++this.unlockEpoch
  }

  private relock(): void {
    this.bumpUnlockEpoch()
    this.unlockPromise = null
    this.gestureRegistry.resetDeduplication()
    this.setUnlockState('locked')
    this.gestureRegistry.attachAll()
  }

  private syncBackendGains(): void {
    const masterGain = this.snapshot.hostMuted || this.snapshot.suspendedByVisibility || this.snapshot.masterMuted
      ? 0
      : this.snapshot.masterVolume
    this.backend?.setMasterGain(masterGain)
    for (const track of ALL_TRACKS) this.syncTrackGain(track)
  }

  private syncTrackGain(track: AudioTrack): void {
    this.backend?.setTrackGain(track, this.getEffectiveGain(track))
  }
}

export function createAudioController(options?: AudioControllerOptions): AudioController {
  return new AudioController(options)
}
