import { createStartupRequests } from '@lumatile/academic-core'

export const startupRequests = createStartupRequests({
  getItem: key => localStorage.getItem(key),
  setItem: (key, value) => localStorage.setItem(key, value),
})
