import { createApp } from 'vue'
import App from './App.vue'
import './style.css'
import { applyFlexGapCompat } from './flexGapCompat'
import './flex-gap-compat.css'
import { initTheme } from './theme'
import { syncSafeAreaInsets } from './systemUi'

initTheme()
applyFlexGapCompat()
void syncSafeAreaInsets()

createApp(App).mount('#app')
