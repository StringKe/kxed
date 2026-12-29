import { echartsPlugin } from '#components/chart'
import { withKxed } from './register'

withKxed((api) => api.use?.(echartsPlugin))
