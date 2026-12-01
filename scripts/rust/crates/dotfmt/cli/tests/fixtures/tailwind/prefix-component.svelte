<!-- Provenance: synthetic prefixed Svelte fixture authored for dotfmt from the
     Tailwind CSS prefix documentation (MIT,
     https://tailwindcss.com/docs/functions-and-directives#import-instead-of-tailwindcss)
     and ARCH.md's Svelte class contexts. Formatting must use the prefix(tw)
     project stylesheet. -->
<script>
  let active = true;
</script>

<div class="tw:p-4 tw:m-2 tw:flex">plain</div>
<div class:list={["tw:p-4 tw:m-2 tw:flex", { 'tw:dark:flex': active }]}>list</div>
