import { fileURLToPath } from 'node:url'

// 都以 / 结尾，直接拼相对路径。
export const WEB = fileURLToPath(new URL('../../', import.meta.url))
export const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
