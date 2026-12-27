<script setup lang="ts">
import { encode } from 'uqr'
import { computed } from 'vue'

const props = defineProps<{ text: string; label: string }>()

/** The white margin the standard asks for, in squares. */
const MARGIN = 4

const code = computed(() => encode(props.text, { ecc: 'M', border: MARGIN }))
const squares = computed(() =>
  code.value.data
    .flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : '')))
    .join(''),
)
</script>

<template>
  <!-- Black on white in every theme: some cameras do not read the reverse. -->
  <svg :viewBox="`0 0 ${code.size} ${code.size}`" role="img" :aria-label="label" shape-rendering="crispEdges">
    <rect width="100%" height="100%" fill="#fff" />
    <path :d="squares" fill="#000" />
  </svg>
</template>
