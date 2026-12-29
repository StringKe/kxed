// 字段是对象时往往也只是替身，方法的签名通常比原来的短，这两种不逐项核对。
type Loose<V> = V extends string | number | boolean | null | undefined ? V : V extends (...args: never[]) => unknown ? (...args: never[]) => unknown : unknown

// 只实现了一部分的替身，按被测代码要的类型交出去。编译器核对字段名属于 T、基本类型的字段值对得上、方法字段是函数；字段齐全的对象不要用它。
export function fake<T extends object>(part: { [K in keyof T]?: Loose<T[K]> }) {
  return part as T
}
