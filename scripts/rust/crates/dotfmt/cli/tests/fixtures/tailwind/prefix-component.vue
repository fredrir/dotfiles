<!-- Provenance: synthetic prefixed Vue fixture authored for dotfmt from the
     Tailwind CSS prefix documentation (MIT,
     https://tailwindcss.com/docs/functions-and-directives#import-instead-of-tailwindcss)
     and ARCH.md's Vue class contexts. Formatting must use the prefix(tw)
     project stylesheet. -->
<template>
  <div class="tw:p-4 tw:m-2 tw:flex">plain</div>
  <div :class="{ 'tw:p-4 tw:m-2 tw:flex': active }">vue</div>
  <div v-bind:class="['tw:p-4 tw:m-2 tw:flex', { 'tw:dark:flex': dark }]">vue-bind</div>
</template>
