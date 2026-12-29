// 真实 Chrome 用例的播报入口：把 announce 放到页面 window 上直接调用。
import { announce } from '../announce'

declare global {
  interface Window {
    announce: typeof announce
  }
}

window.announce = announce
