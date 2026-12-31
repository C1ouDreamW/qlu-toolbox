import { createApp } from 'vue'
import App from './App.vue'
import { installDesktopBridge } from './bridge'
import { noteRuntimeException } from './diagnostics'
import './styles.css'

void installDesktopBridge().then(() => {
  const app = createApp(App)
  const prior = app.config.errorHandler
  app.config.errorHandler = (error, instance, info) => {
    noteRuntimeException('vue')
    if (prior) prior(error, instance, info)
    else if (import.meta.env.DEV) throw error
    else console.error(error)
  }
  window.addEventListener('unhandledrejection', () => noteRuntimeException('promise'))
  window.addEventListener('error', () => noteRuntimeException('vue'))
  app.mount('#app')
})
