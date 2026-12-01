<script lang="ts">
  import { useBox } from '../box.svelte';

  const box = useBox();
  // The canvas is loaded only when the page opens, so the Island and the other pages start as fast as before.
  const view = import('../lib/FlowsView.svelte');
</script>

<header class="page-head">
  <div>
    <h1>Flows</h1>
    <p class="sub">Tools joined into one job that can run by itself.</p>
  </div>
</header>
{#await view}
  <div class="catalog-loading"><span class="spinner"></span><span>Loading flows…</span></div>
{:then { default: FlowsView }}
  <FlowsView tools={box.tools} onToolsChanged={box.acceptToolCatalog} />
{:catch error}
  <div class="field-error" role="alert">Flows could not open: {error instanceof Error ? error.message : String(error)}</div>
{/await}
