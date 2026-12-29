import { component } from '#runtime/behavior/alpine'

// 密码与密钥输入的明文开关，作用域在字段外壳上：输入框的 type 与显示键都读 reveal。
export function reveal() {
  return component({
    reveal: false,
    toggleReveal() {
      this.reveal = !this.reveal
    },
  })
}
