import { createApp } from 'vue'
import App from './App.vue'
import './style.css'
import { applyFlexGapCompat } from './flexGapCompat'
import './flex-gap-compat.css'
import { initTheme } from './theme'
import { syncSafeAreaInsets } from './systemUi'
import { logDiagnostic } from './diagnostics'
import { diagnosticCooldown } from './feedback'

initTheme()
applyFlexGapCompat()
void syncSafeAreaInsets()
void diagnosticCooldown().catch(() => {})

const app = createApp(App)
const prior = app.config.errorHandler
app.config.errorHandler = (error, instance, info) => {
  logDiagnostic('runtime', 'render', 'exception', { errorCode: 'unexpected', environment: { runtime: 'vue' } })
  if (prior) prior(error, instance, info)
  else if (import.meta.env.DEV) throw error
  else console.error(error)
}
window.addEventListener('unhandledrejection', () => {
  logDiagnostic('runtime', 'render', 'exception', { errorCode: 'unexpected', environment: { runtime: 'promise' } })
})
window.addEventListener('error', () => {
  logDiagnostic('runtime', 'render', 'exception', { errorCode: 'unexpected', environment: { runtime: 'vue' } })
})
app.mount('#app')
