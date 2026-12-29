import { heatmapOverlayPlugin } from '#components/chart'
import { withKxed } from './register'

withKxed((api) => api.use?.(heatmapOverlayPlugin))
