import type { GameFontProfile, GameI18n } from '@kxed/game-core'
import type { MessageArgs } from '@kxed/fluent'
import { BitmapText, type Text } from 'pixi.js'
import { createRenderEffect, untrack } from 'solid-js'
import { createSceneRoot, type SceneRootHandle } from './reactive.js'

const BIDI_ISOLATES = /[\u2066-\u2069]/g
const RIGHT_TO_LEFT_ISOLATE = '\u2067'
const POP_ISOLATE = '\u2069'

export interface FluentTextOptions {
  i18n: Pick<GameI18n, 't' | 'fontProfile'>
  key: string
  /** 传函数时跟踪其中读取的信号。 */
  args?: MessageArgs | (() => MessageArgs)
  /** 随语言更新字体、行高、字距与左右对齐，默认开启。位图文字的字体由图集决定，始终不改。 */
  syncStyle?: boolean
}

function mirrorAlign(align: Text['style']['align']): Text['style']['align'] {
  if (align === 'left') return 'right'
  return align === 'right' ? 'left' : align
}

/** 画布默认从左到右排版。逐行加隔离符，句末标点和混排的数字才落在正确一侧。 */
function isolateRightToLeft(text: string): string {
  return text
    .split('\n')
    .map((line) => (line ? `${RIGHT_TO_LEFT_ISOLATE}${line}${POP_ISOLATE}` : line))
    .join('\n')
}

/** 把一条 Fluent 文案绑定到 Pixi 文字节点：语言、参数或云端文案变化时原地更新，节点销毁时自动解除。 */
export function bindFluentText(node: Text | BitmapText, options: FluentTextOptions): SceneRootHandle<void> {
  const { i18n, key, args } = options
  const isBitmap = node instanceof BitmapText
  const syncStyle = options.syncStyle !== false && !isBitmap
  const { align, letterSpacing } = node.style

  const read = (): { text: string; profile: GameFontProfile } => ({
    text: i18n.t(key, typeof args === 'function' ? args() : args),
    profile: i18n.fontProfile(),
  })

  const apply = ({ text, profile }: ReturnType<typeof read>): void => {
    if (node.destroyed) return
    const rtl = profile.dir === 'rtl'
    if (syncStyle) {
      const { style } = node
      style.fontFamily = profile.fontFamily
      style.lineHeight = Math.round(style.fontSize * profile.lineHeight)
      // 字距会拆断连写和合字，只在拉丁等文字上保留原值。
      style.letterSpacing = profile.letterSpacing === '0' ? 0 : letterSpacing
      style.align = rtl ? mirrorAlign(align) : align
    }
    // 位图字体没有隔离符的字形，留着会画出缺字方块。
    node.text = isBitmap ? text.replace(BIDI_ISOLATES, '') : rtl ? isolateRightToLeft(text) : text
  }

  // effect 在下一次冲刷才执行，先写一次，加入场景的第一帧就有文字。
  apply(untrack(read))
  return createSceneRoot(node, () => {
    createRenderEffect(read, apply)
  })
}
