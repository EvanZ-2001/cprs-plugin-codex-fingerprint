import { createApp } from 'vue'
import App from './App.vue'
import { installPreview } from './preview'
import '@codex-proxy/ui/styles.css'
import './styles/index.css'

const preview = import.meta.env.DEV && !window.codexProxyPlugin
if (preview)
  installPreview()
createApp(App, { preview }).mount('#app')
