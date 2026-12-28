import { createApp } from 'vue'
import App from './App.vue'
import { installDesktopBridge } from './bridge'
import './styles.css'

void installDesktopBridge().then(() => createApp(App).mount('#app'))
