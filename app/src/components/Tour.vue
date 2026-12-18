<script setup lang="ts">
// First-run tutorial. The "?" in the top bar opens it again.
import { onMounted, ref } from 'vue'
import { onWindows } from '../platform'

const SEEN = 'mypal-tour'
const steps = [
  'Welcome to myPal. It checks your writing and remembers your mistakes.',
  'Bring your own AI key. Open Settings › AI model and pick a provider.',
  onWindows ? 'Write in the Improve view to check your text.' : 'Allow Accessibility, then write in any app. Click an underline to fix it.',
  'Translate turns your text into another language. Improve rewrites it.',
  'Mistakes shows your patterns. Goals turns them into practice.',
]
const dialog = ref<HTMLDialogElement>()
const at = ref(0)

function open() {
  at.value = 0
  dialog.value?.showModal()
}
// Storage can be blocked: then the tutorial shows on each start, and the app still works.
function markSeen() {
  try { localStorage.setItem(SEEN, 'seen') } catch {}
}
onMounted(() => {
  let seen = false
  try { seen = localStorage.getItem(SEEN) === 'seen' } catch {}
  if (!seen) open()
})
defineExpose({ open })
</script>

<template>
  <dialog ref="dialog" class="tour" aria-label="Tutorial" @close="markSeen">
    <p class="muted small">Step {{ at + 1 }} of {{ steps.length }}</p>
    <p class="tour__text" aria-live="polite">{{ steps[at] }}</p>
    <div class="actions">
      <button type="button" class="btn btn--quiet" :disabled="at === 0" @click="at--">Back</button>
      <!-- One button for Next and Done, so keyboard focus stays on it at the last step. -->
      <button type="button" class="btn" autofocus @click="at < steps.length - 1 ? at++ : dialog?.close()">{{ at < steps.length - 1 ? 'Next' : 'Done' }}</button>
      <button v-if="at < steps.length - 1" type="button" class="link small" @click="dialog?.close()">Skip</button>
    </div>
  </dialog>
</template>
