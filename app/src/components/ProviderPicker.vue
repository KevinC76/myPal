<script setup lang="ts">
// One AI endpoint (F7-AC8/9): provider, base URL, key (Keychain), model. Used for chat and for
// embeddings; every row is its own line (F9-AC4).
import { computed, onMounted, ref, watch } from 'vue'
import { api, type Provider } from '../api'
import { onWindows } from '../platform'

const vault = onWindows ? 'Credential Manager' : 'Keychain'

const props = defineProps<{ kind: 'chat' | 'embed'; providers: Provider[]; provider: string; url: string; model: string; busy?: boolean }>()
const emit = defineEmits<{ save: [patch: Record<string, string>]; keys: [] }>()

const id = ref(props.provider)
const url = ref(props.url)
const model = ref(props.model)
const key = ref('')
const msg = ref('')
const models = ref<string[]>([])
const listNote = ref('')

const preset = computed(() => props.providers.find((p) => p.id === id.value))
const choices = computed(() => props.providers.filter((p) => props.kind === 'chat' || p.embeddings))
const urlRequired = computed(() => !!preset.value && preset.value.id !== 'meridian' && !preset.value.base)
const f = (n: string) => `${props.kind}-${n}`

async function loadModels() {
  models.value = []; listNote.value = 'Loading models'
  if (urlRequired.value && !url.value.trim()) { listNote.value = 'Add the base URL to list its models.'; return }
  try {
    const r = await api<{ ids: string[]; error?: string }>(`/models?provider=${encodeURIComponent(id.value)}&url=${encodeURIComponent(url.value.trim())}`)
    models.value = r.ids
    listNote.value = r.error ? `No model list (${r.error}). Type the model id.` : `${r.ids.length} models available.`
  } catch (e) { listNote.value = (e as Error).message }
}
onMounted(loadModels)
watch(id, () => { url.value = ''; loadModels() })

async function saveKey() {
  msg.value = ''
  try {
    await api(`/providers/${id.value}/key`, { method: 'PUT', body: { key: key.value } })
    key.value = ''; msg.value = `Key saved in ${vault}.`
    emit('keys'); loadModels()
  } catch (e) { msg.value = (e as Error).message }
}
async function removeKey() {
  await api(`/providers/${id.value}/key`, { method: 'DELETE' })
  msg.value = 'Key removed.'
  emit('keys')
}

function save() {
  emit('save', { [`${props.kind}_provider`]: id.value, [`${props.kind}_url`]: url.value.trim(), [`${props.kind}_model`]: model.value.trim() })
}
</script>

<template>
  <form class="form" @submit.prevent="save">
    <label class="field"><span>Provider</span>
      <select :id="f('provider')" v-model="id" :name="f('provider')">
        <option v-for="p in choices" :key="p.id" :value="p.id">{{ p.name }}</option>
      </select>
    </label>
    <label v-if="id !== 'meridian'" class="field"><span>Base URL</span>
      <input v-model="url" :name="f('url')" type="url" autocomplete="off" :required="urlRequired" :placeholder="preset?.base || 'http://host:port/v1'" @change="loadModels" />
    </label>
    <p v-else class="muted small">Meridian runs on this stack. Its key is created by Check connection.</p>
    <template v-if="id !== 'meridian'">
      <label class="field"><span>API key{{ preset?.needs_key ? '' : ' (optional)' }}</span>
        <input v-model="key" :name="f('key')" type="password" autocomplete="off" :placeholder="preset?.key_set ? `Saved in ${vault}` : 'Paste the key'" />
      </label>
      <div class="actions">
        <button type="button" class="btn btn--quiet" :disabled="!key.trim()" @click="saveKey">Save key</button>
        <button v-if="preset?.key_set" type="button" class="link small" @click="removeKey">Remove key</button>
      </div>
      <p class="helper small" role="status">{{ msg }}</p>
    </template>
    <label class="field"><span>Model</span>
      <input v-model="model" :name="f('model')" :list="f('models')" autocomplete="off" required :placeholder="kind === 'chat' ? 'gpt-4o-mini' : 'text-embedding-3-small'" />
      <datalist :id="f('models')"><option v-for="m in models" :key="m" :value="m" /></datalist>
    </label>
    <p class="helper small" role="status">{{ listNote }}</p>
    <div class="actions">
      <button type="submit" class="btn" :disabled="busy" :aria-busy="busy">{{ busy ? 'Saving' : kind === 'chat' ? 'Use for chat' : 'Use for embeddings' }}</button>
    </div>
  </form>
</template>
