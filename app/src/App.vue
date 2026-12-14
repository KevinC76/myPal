<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { api, type Status } from './api'
import { route } from './route'
import Mistakes from './views/Mistakes.vue'
import Translate from './views/Translate.vue'
import Improve from './views/Improve.vue'
import Goals from './views/Goals.vue'
import Settings from './views/Settings.vue'

const views = { mistakes: Mistakes, translate: Translate, improve: Improve, goals: Goals, settings: Settings }
const names: Record<string, string> = { mistakes: 'Mistakes', translate: 'Translate', improve: 'Improve', goals: 'Goals', settings: 'Settings' }
const current = computed(() => views[route.value.view as keyof typeof views] ?? Mistakes)

const status = ref<Status | null>(null)
const failed = ref('')
async function refresh() {
  try { status.value = await api<Status>('/status'); failed.value = '' }
  catch (e) { failed.value = (e as Error).message }
}
let timer = 0
onMounted(() => { refresh(); timer = window.setInterval(refresh, 10000) })
onUnmounted(() => clearInterval(timer))

const stack = computed(() => {
  if (failed.value) return { text: 'Agent not reachable', kind: 'out' }
  const s = status.value
  if (!s) return { text: 'Checking', kind: 'out' }
  if (!s.chirondb.ok) return { text: 'ChironDB down', kind: 'out' }
  if (!s.meridian.ok) return { text: 'Meridian down', kind: 'out' }
  if (!s.meridian_key || !s.embed_dim) return { text: 'Not set up', kind: 'out' }
  if (s.demo_mode) return { text: 'Demo mode', kind: 'out' }
  if (s.paused) return { text: 'Paused', kind: 'out' }
  return { text: 'Checking as you write', kind: 'in' }
})
const needsSetup = computed(() => status.value && (!status.value.meridian_key || !status.value.embed_dim))
</script>

<template>
  <header class="bar">
    <a class="wordmark" href="#/mistakes" aria-label="myPal, mistakes"><img src="/favicon.png" width="28" height="28" alt="" />myPal</a>
    <nav class="tabs" aria-label="Views">
      <a v-for="(n, key) in names" :key="key" :href="`#/${key}`" :aria-current="route.view === key ? 'page' : undefined">{{ n }}</a>
    </nav>
    <a class="tag" :class="`tag--${stack.kind}`" href="#/settings">{{ stack.text }}</a>
  </header>
  <main class="container screen">
    <p v-if="needsSetup && route.view !== 'settings'" class="notice">
      myPal is not connected to Meridian yet. <a href="#/settings">Finish setup</a>
    </p>
    <p v-if="status?.demo_mode && route.view !== 'settings'" class="notice">
      Demo mode: Meridian has no LLM provider, so answers are placeholders. Add a provider key in <code>.env</code>.
    </p>
    <component :is="current" :status="status" @changed="refresh" />
  </main>
</template>
