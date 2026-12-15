<script>
  // "Archive…" for one project: confirm box, then the same zip -> verify -> remove -> ghost node job
  // as the Cleanup tab. Projects too big for the Recycle Bin can only be archived by deleting the
  // originals once the zip checks out, so the box says so and asks for an explicit tick.
  import { invoke } from '@tauri-apps/api/core';
  import { onDestroy } from 'svelte';
  import { fmtBytes, fmtAgo } from './format.js';
  import { privacy, pv } from './privacy.svelte.js';

  let { path, label, size = 0, newest = 0, kind = 'project', onchanged } = $props();

  let open = $state(false);
  let cap = $state(undefined); // Recycle Bin limit for this drive, bytes (null: unknown)
  let agree = $state(false);
  let job = $state('');
  let phase = $state('');
  let err = $state('');
  let unlisten = [];

  // Leave headroom: the bin may already hold other things.
  const tooBig = $derived(cap != null && size > cap * 0.9);
  const recent = $derived(newest && Date.now() / 1000 - newest < 30 * 86400);

  async function toggle() {
    err = '';
    agree = false;
    open = !open;
    if (open && cap === undefined) cap = await invoke('recycle_capacity', { path }).catch(() => null);
  }

  // The job keeps running in the background (the Cleanup tab shows it); just stop listening.
  onDestroy(() => unlisten.forEach((f) => f()));

  async function go() {
    err = '';
    try {
      const { listen } = await import('@tauri-apps/api/event');
      const op = tooBig ? 'archive_delete' : 'archive';
      job = await invoke('cleanup_run', { op, path, kind, label: `Archive ${label}` });
      open = false;
      phase = 'starting';
      unlisten.push(await listen('cleanup-progress', (e) => { if (e.payload.job === job) phase = e.payload.phase; }));
      unlisten.push(await listen('cleanup-done', (e) => {
        if (e.payload.job !== job) return;
        job = '';
        unlisten.forEach((f) => f());
        unlisten = [];
        if (e.payload.ok) onchanged?.();
        else err = e.payload.message;
      }));
    } catch (e) {
      job = '';
      err = String(e);
    }
  }
</script>

<div class="ab">
  <button class="btn" disabled={!!job} onclick={toggle} title={job ? phase : 'Zip it to your Archive folder and clear it off this drive'}>
    {job ? `Archiving… ${phase}` : '🗄 Archive…'}
  </button>
  {#if open && !job}
    <div class="box">
      {#if cap === undefined}
        <p class="mut">Checking the Recycle Bin…</p>
      {:else}
        <p>
          Zips <b class:pvt={privacy.on}>{pv(label)}</b> ({fmtBytes(size)}) into your Archive folder under <code>Projects</code>
          and checks every file in the zip.
          {#if tooBig}
            Then it <b class="bad">deletes the originals for good</b>: at {fmtBytes(size)} it's too big for this drive's
            Recycle Bin ({fmtBytes(cap)}). The zip becomes the only copy.
          {:else}
            Then it sends the original folder to the Recycle Bin.
          {/if}
          It stays on the map as a faded dot you can Restore any time.
        </p>
        {#if recent}<p class="warn">Changed {fmtAgo(newest)}. Close anything that has it open first.</p>{/if}
        {#if tooBig}
          <label class="agree"><input type="checkbox" bind:checked={agree} /> I understand the originals can only come back from the zip</label>
        {/if}
        <div class="row">
          <button class="btn primary" disabled={tooBig && !agree} onclick={go}>{tooBig ? 'Archive and delete originals' : 'Archive'}</button>
          <button class="btn" onclick={() => (open = false)}>Cancel</button>
        </div>
      {/if}
    </div>
  {/if}
  {#if err}<p class="bad small">{err}</p>{/if}
</div>

<style>
  /* the button sits in its parent's row of buttons; the box and errors take a full line under it */
  .ab { display: contents; }
  .btn { padding: 5px 10px; border-radius: 7px; border: 1px solid var(--line); color: var(--accent); font-size: 12px; display: inline-flex; align-items: center; gap: 6px; }
  .btn:not(:disabled):hover { border-color: var(--accent); background: #12302f; }
  .btn:disabled { opacity: 0.6; }
  .btn.primary { background: #134e4a; border-color: #2dd4bf; color: #ccfbf1; }
  .box { flex-basis: 100%; width: 100%; border: 1px solid var(--line); border-radius: 8px; padding: 8px 10px; font-size: 12px; line-height: 1.45; box-sizing: border-box; }
  .box p { margin: 0 0 6px; }
  .box code { font-size: 11px; }
  .row { display: flex; gap: 6px; flex-wrap: wrap; }
  .agree { display: flex; gap: 6px; align-items: center; margin: 0 0 8px; }
  .warn { color: #fbbf24; }
  .bad { color: #f87171; }
  .mut { color: var(--muted); }
  .small { flex-basis: 100%; font-size: 12px; margin: 2px 0; }
</style>
