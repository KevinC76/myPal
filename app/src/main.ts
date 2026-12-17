import { createApp } from 'vue'
import '@fontsource/epilogue/400.css'
import '@fontsource/epilogue/600.css'
import '@fontsource/epilogue/700.css'
import '@fontsource/ibm-plex-mono/400.css'
import './styles/app.css'
import App from './App.vue'

// Theme before mount (F9-AC7): absent = myPal, the :root tokens.
const theme = localStorage.getItem('mypal-theme')
if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme

createApp(App).mount('#app')
