import type { BrowserContext } from 'playwright-core'

declare global {
  interface Window {
    /** 取页面里必有的元素，取不到就报出选择器。只在测试页面里有。 */
    element<T extends Element = HTMLElement>(selector: string, root?: ParentNode): T
    /** 取页面里必有的值，例如可选的 `window.Kxed`。只在测试页面里有。 */
    defined<T>(value: T, what?: string): NonNullable<T>
  }
}

// 交给 page.evaluate 的函数在页面里执行，用不到测试文件的导入，所以同样的取值函数在页面里另装一份。
export function installPageHelpers(context: BrowserContext) {
  return context.addInitScript(() => {
    window.defined = (value, what = '值') => {
      if (value == null) throw new Error(`${what} 不存在`)
      return value
    }
    window.element = <T extends Element>(selector: string, root: ParentNode = document) => window.defined(root.querySelector<T>(selector), selector)
  })
}
