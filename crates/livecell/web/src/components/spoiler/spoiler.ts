import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

export interface SpoilerOptions {
  open?: boolean
}

interface SpoilerState {
  open: boolean
  overflow: boolean
  init(): void
}

// 折叠时内容没有溢出就不显示展开按钮；测量推迟到 $nextTick，此刻 body 的 x-ref 已登记。
export function spoiler(options: SpoilerOptions = {}): Component<SpoilerState> {
  return {
    open: options.open === true,
    overflow: true,
    init() {
      const self = this as SpoilerState & AlpineMagics
      self.$nextTick(() => {
        const body = self.$refs.body
        self.overflow = self.open || (!!body && body.scrollHeight > body.clientHeight + 1)
      })
    },
  }
}
