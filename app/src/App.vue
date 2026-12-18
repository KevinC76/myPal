<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { api, type Status } from './api'
import { route } from './route'
import Mistakes from './views/Mistakes.vue'
import Translate from './views/Translate.vue'
import Improve from './views/Improve.vue'
import Goals from './views/Goals.vue'
import Settings from './views/Settings.vue'
import Tour from './components/Tour.vue'
import { CircleQuestionMark, Languages, PenLine, Settings as SettingsIcon, SpellCheck, Target } from '@lucide/vue'

const views = { mistakes: Mistakes, translate: Translate, improve: Improve, goals: Goals, settings: Settings }
// Settings is the last sidebar item, pinned to the bottom (last in the narrow bar); the status tag at the top right also opens it.
const nav = [
  { key: 'mistakes', name: 'Mistakes', icon: SpellCheck },
  { key: 'translate', name: 'Translate', icon: Languages },
  { key: 'improve', name: 'Improve', icon: PenLine },
  { key: 'goals', name: 'Goals', icon: Target },
]
const current = computed(() => views[route.value.view as keyof typeof views] ?? Mistakes)

const status = ref<Status | null>(null)
const tour = ref<InstanceType<typeof Tour>>()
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
  if (!s.llm.ok) return { text: 'AI provider down', kind: 'out' }
  if (!s.llm_key || !s.embed_dim) return { text: 'Not set up', kind: 'out' }
  if (s.demo_mode) return { text: 'Demo mode', kind: 'out' }
  if (s.paused) return { text: 'Paused', kind: 'out' }
  return { text: 'Checking as you write', kind: 'in' }
})
const needsSetup = computed(() => status.value && (!status.value.llm_key || !status.value.embed_dim))
</script>

<template>
  <div class="shell">
    <aside class="side">
      <a class="wordmark" href="#/mistakes" aria-label="myPal, mistakes"><img src="/favicon.png" width="28" height="28" alt="" /><span>myPal</span></a>
      <nav class="nav" aria-label="Views">
        <a v-for="n in nav" :key="n.key" :href="`#/${n.key}`" :aria-current="route.view === n.key ? 'page' : undefined" :title="n.name">
          <component :is="n.icon" aria-hidden="true" /><span>{{ n.name }}</span>
        </a>
      </nav>
      <a class="nav-end" href="#/settings" :aria-current="route.view === 'settings' ? 'page' : undefined" title="Settings"><SettingsIcon aria-hidden="true" /><span>Settings</span></a>
    </aside>
    <div>
      <div class="topbar">
        <a class="tag" :class="`tag--${stack.kind}`" href="#/settings">{{ stack.text }}</a>
        <button type="button" class="icon-btn icon-btn--bare" aria-label="Show the tutorial" title="Show the tutorial" @click="tour?.open()"><CircleQuestionMark aria-hidden="true" /></button>
      </div>
      <main class="container screen">
        <p v-if="needsSetup && route.view !== 'settings'" class="notice">
          myPal is not connected to an AI provider yet. <a href="#/settings">Finish setup</a>
        </p>
        <p v-if="status?.demo_mode && route.view !== 'settings'" class="notice">
          Demo mode: the AI provider gives placeholder answers. Pick a real provider in <a href="#/settings">Settings</a>, or add a provider key to Meridian’s <code>.env</code>.
        </p>
        <component :is="current" :status="status" @changed="refresh" />
      </main>
    </div>
    <Tour ref="tour" />
  </div>
</template>
