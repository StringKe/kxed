// 取用例认定必有的值，例如 Map 里的一项、数组的最后一项、boundingBox()；取不到就让用例失败，并说明缺的是什么。
export function defined<T>(value: T, what = '值'): NonNullable<T> {
  if (value == null) throw new Error(`${what} 不存在`)
  return value
}
