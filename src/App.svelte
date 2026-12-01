<script>
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { enable, disable, isEnabled } from '@tauri-apps/plugin-autostart';
  import { onMount } from 'svelte';
  import Treemap from './Treemap.svelte';
  import GraphView from './GraphView.svelte';
  import BackupView from './BackupView.svelte';
  import CleanupView from './CleanupView.svelte';
  import HealthView from './HealthView.svelte';
  import TimelineView from './TimelineView.svelte';
  import ProjectsView from './ProjectsView.svelte';
  import AskView from './AskView.svelte';
  import { fmtBytes, fmtCount, fmtAgo, fmtDate } from './format.js';
  import { privacy, pv } from './privacy.svelte.js';

  let drives = $state([]);
  let scans = $state([]);
  let view = $state(null);
  let progress = $state(null);
  let hover = $state(null);
  let autostart = $state(false);
  let fast = $state(false);
  let fastBusy = $state(false);
  let error = $state('');
  let tab = $state('map');
  let graphData = $state(null);
  let graphLoading = $state(false);
  let backupData = $state(null);
  let settings = $state(null); // show mode + privacy (settings.json)
  let showNote = $state('');
  let healthCount = $state(0);
  let scrOn = $state(false); // Windows uses Cartographer.scr as its screensaver
  let cleanupBusy = $state(''); // phase of a running archive / delete / restore
  let cleanupQueued = $state(0); // jobs waiting after it
  let bgScan = $state(false); // a live-update rescan is running

  const scanFor = (letter) => scans.find((s) => s.root.toUpperCase().startsWith(letter + ':'));
  const kids = $derived(view?.node?.children ?? []);
  const total = $derived(view?.node?.size ?? 0);

  async function refresh() {
    drives = await invoke('drives');
    scans = await invoke('scans');
  }

  async function openScan(scan, dirId = null) {
    const v = await invoke('view', { scanId: scan.id, dirId });
    if (v) view = v;
  }

  async function openDir(id) {
    if (!view) return;
    const v = await invoke('view', { scanId: view.scan_id, dirId: id });
    if (v) { view = v; hover = null; }
  }

  function up() {
    if (view && view.crumbs.length > 1) openDir(view.crumbs[view.crumbs.length - 2].id);
  }

  async function scan(letter) {
    error = '';
    try {
      progress = { root: letter + ':\\', files: 0, dirs: 0, bytes: 0, seconds: 0 };
      await invoke('start_scan', { root: letter + ':\\' });
    } catch (e) {
      progress = null;
      error = String(e);
    }
  }

  async function toggleAutostart() {
    try {
      if (autostart) await disable(); else await enable();
      autostart = await isEnabled();
    } catch (e) { error = String(e); }
  }

  async function toggleFast() {
    fastBusy = true;
    error = '';
    try { fast = await invoke('set_fast_scan', { on: !fast }); }
    catch (e) { error = String(e); }
    fastBusy = false;
  }

  function phaseLabel(p) {
    if (p.phase === 'reading index' && p.total_records && p.records >= p.total_records) return 'building map';
    return p.phase;
  }

  async function loadGraph() {
    graphLoading = true;
    try { graphData = await invoke('graph'); }
    catch (e) { error = String(e); }
    graphLoading = false;
  }

  async function showBackups() {
    tab = 'backups';
    try { backupData = await invoke('backup_report'); }
    catch (e) { error = String(e); }
  }

  function showMap() {
    tab = 'map';
    if (!graphData && !graphLoading && scans.length) { loadGraph(); return; }
    if (!graphData && !graphLoading && scans.length) loadGraph();
  }

  async function openSpace(scanId, dirId) {
    const v = await invoke('view', { scanId, dirId });
    if (v) { view = v; hover = null; tab = 'space'; }
  }

  function openDrive(s) {
    tab = 'space';
    openScan(s);
  }

  function onKey(e) {
    if (tab !== 'space' || ['INPUT', 'TEXTAREA'].includes(e.target?.tagName)) return;
    if (e.key === 'Backspace' || e.key === 'Escape') up();
  }

  function applyPrivacy() {
    privacy.on = !!settings && (settings.privacy || (settings.privacy_with_obs && privacy.obs));
  }

  async function saveSettings() {
    try { await invoke('set_settings', { settings }); } catch (e) { error = String(e); }
    applyPrivacy();
  }

  async function installScr() {
    error = '';
    try {
      await invoke('screensaver_install');
      showNote = 'Windows Screen Saver Settings is open with Cartographer selected: pick the wait time and press OK. You can then turn off "Show mode after" above so only Windows starts it.';
      setTimeout(async () => { scrOn = await invoke('screensaver_status'); }, 15000);
    } catch (e) { error = String(e); }
  }

  async function previewShow() {
    const st = await invoke('show_status');
    showNote = st.blocked ? `Note: it won't start by itself right now (${st.blocked}).` : '';
    await invoke('show_preview');
  }

  onMount(() => {
    const un = [];
    (async () => {
      await refresh();
      try { autostart = await isEnabled(); } catch {}
      fast = await invoke('helper_status');
      const c = scanFor('C') ?? scans[0];
      if (c) openScan(c);
      if (scans.length) loadGraph(); else tab = 'space';
      if (await invoke('is_scanning')) progress = { root: '', files: 0, dirs: 0, bytes: 0, seconds: 0 };
      un.push(await listen('scan-progress', (e) => (progress = e.payload)));
      un.push(await listen('scan-started', () => { if (!progress) { bgScan = true; progress = { root: '', files: 0, dirs: 0, bytes: 0, seconds: 0 }; } }));
      un.push(await listen('scan-done', async (e) => {
        progress = null;
        bgScan = false;
        await refresh();
        const s = scans.find((x) => x.id === e.payload.scan_id);
        if (s) openScan(s);
        loadGraph();
        if (tab === 'backups') showBackups();
      }));
      un.push(await listen('scan-error', (e) => { progress = null; error = String(e.payload); }));
      settings = await invoke('get_settings');
      invoke('screensaver_status').then((v) => (scrOn = v)).catch(() => {});
      invoke('health_report').then((h) => (healthCount = h.checks.filter((c) => c.status === 'bad' || c.status === 'warn').length)).catch(() => {});
      privacy.obs = (await invoke('show_status')).obs;
      applyPrivacy();
      un.push(await listen('obs-changed', (e) => { privacy.obs = !!e.payload; applyPrivacy(); }));
      const cleanupJobs = (j) => { cleanupBusy = j.running?.phase ?? ''; cleanupQueued = j.queue.length; };
      un.push(await listen('cleanup-jobs', (e) => cleanupJobs(e.payload)));
      un.push(await listen('cleanup-progress', (e) => (cleanupBusy = e.payload.phase)));
      invoke('cleanup_jobs').then(cleanupJobs).catch(() => {});
    })();
    return () => un.forEach((f) => f());
  });

  const info = $derived(hover ?? view?.node);
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <aside>
    <div class="brand">
      <img src="/icon.png" alt="" />
      <div>
        <h1>Cartographer</h1>
        <p>v0.7 · map, projects, ask Claude &amp; more</p>
      </div>
    </div>

    <h2>Drives</h2>
    {#each drives as d (d.letter)}
      {@const s = scanFor(d.letter)}
      {@const used = d.total - d.free}
      {@const pct = d.total ? used / d.total : 0}
      {@const active = tab === 'space' && view && s && view.scan_id === s.id}
      <div class="drive" class:active>
        <button class="dmain" disabled={!s} onclick={() => s && openDrive(s)}>
          <div class="drow">
            <span class="letter">{d.letter}:</span>
            <span class="label">{d.label || (d.kind === 'removable' ? 'USB drive' : 'Local disk')}</span>
            <span class="free">{fmtBytes(d.free)} free</span>
          </div>
          <div class="bar"><div style="width:{pct * 100}%" class:warn={pct > 0.9}></div></div>
          <div class="meta">
            {#if s}
              {fmtBytes(used)} of {fmtBytes(d.total)} · scanned {fmtAgo(s.started)} in {(s.duration_ms / 1000).toFixed(1)} s{s.method === 'fast' ? ' ⚡' : ''}
            {:else}
              {fmtBytes(used)} of {fmtBytes(d.total)} · not scanned yet
            {/if}
          </div>
        </button>
        <button class="scanbtn" disabled={!!progress} onclick={() => scan(d.letter)} title="Scan {d.letter}:">
          {s ? '↻' : 'Scan'}
        </button>
      </div>
    {/each}

    {#if progress}
      <div class="progress">
        <div class="spinner"></div>
        <div>
          <b>Scanning {progress.root}{phaseLabel(progress) ? ` · ${phaseLabel(progress)}` : ''}</b>
          {#if progress.total_records && phaseLabel(progress) === 'reading index'}
            <span>{Math.round((progress.records / progress.total_records) * 100)}% of {fmtCount(progress.total_records)} records · {progress.seconds?.toFixed(1)} s</span>
          {:else}
            <span>{fmtCount(progress.files)} files · {fmtBytes(progress.bytes)} · {progress.seconds?.toFixed(1)} s</span>
          {/if}
        </div>
      </div>
    {/if}
    {#if error}<div class="error">{error}</div>{/if}

    <div class="spacer"></div>
    <div class="fast" class:on={fast}>
      <div>
        <b>⚡ Fast scan {fast ? 'on' : 'off'}</b>
        <span>{fast ? 'Reads the drive index directly. NTFS drives scan in seconds.' : 'Reads the drive index directly. Needs admin once (one Windows prompt).'}</span>
      </div>
      <button disabled={fastBusy || !!progress} onclick={toggleFast}>{fastBusy ? '…' : fast ? 'Turn off' : 'Turn on'}</button>
    </div>
    {#if settings}
      <div class="opts">
        <label class="toggle">
          <input type="checkbox" bind:checked={settings.show_enabled} onchange={saveSettings} />
          <span>Show mode after
            <select bind:value={settings.idle_minutes} onchange={saveSettings} disabled={!settings.show_enabled}>
              {#each [2, 5, 10, 15, 30, 60] as m (m)}<option value={m}>{m}</option>{/each}
            </select> min away</span>
        </label>
        <div class="subrow">
          <button class="mini" onclick={previewShow}>▶ Preview</button>
          <span>stops after
            <select bind:value={settings.show_minutes} onchange={saveSettings}>
              {#each [5, 10, 20, 30, 60] as m (m)}<option value={m}>{m}</option>{/each}
            </select> min</span>
        </div>
        {#if showNote}<p class="hint">{showNote}</p>{/if}
        <div class="subrow">
          {#if scrOn}
            <span class="okline">✓ Also your Windows screensaver</span>
            <button class="mini" onclick={installScr}>Settings</button>
          {:else}
            <button class="mini" onclick={installScr} title="Opens Windows' Screen Saver Settings with Cartographer selected">Use as Windows screensaver…</button>
          {/if}
        </div>
        <label class="toggle">
          <input type="checkbox" bind:checked={settings.privacy} onchange={saveSettings} />
          <span>Privacy mode {privacy.on && !settings.privacy ? '(on: OBS is open)' : ''}</span>
        </label>
        <label class="toggle sub">
          <input type="checkbox" bind:checked={settings.privacy_with_obs} onchange={saveSettings} />
          <span>Turn on automatically when OBS is open</span>
        </label>
        <label class="toggle">
          <input type="checkbox" bind:checked={settings.auto_refresh} onchange={saveSettings} />
          <span>Auto-update the map every
            <select bind:value={settings.refresh_minutes} onchange={saveSettings} disabled={!settings.auto_refresh}>
              {#each [15, 30, 60, 120] as m (m)}<option value={m}>{m}</option>{/each}
            </select> min</span>
        </label>
        <label class="toggle">
          <input type="checkbox" checked={autostart} onchange={toggleAutostart} />
          <span>Start with Windows (in tray)</span>
        </label>
      </div>
    {/if}
    <p class="hint">Closing the window keeps Cartographer in the tray. Quit from the tray icon.</p>
  </aside>

  <main>
    <header>
      <div class="tabs">
        <button class:on={tab === 'map'} onclick={showMap}>Map</button>
        <button class:on={tab === 'space'} onclick={() => (tab = 'space')}>Space</button>
        <button class:on={tab === 'backups'} onclick={showBackups}>Backups</button>
        <button class:on={tab === 'cleanup'} onclick={() => (tab = 'cleanup')} title={cleanupBusy ? `Working: ${cleanupBusy}${cleanupQueued ? `, ${cleanupQueued} queued` : ''}` : undefined}>Cleanup{#if cleanupBusy}<span class="busy"></span>{#if cleanupQueued}<em class="qn">+{cleanupQueued}</em>{/if}{/if}</button>
        <button class:on={tab === 'projects'} onclick={() => (tab = 'projects')}>Projects</button>
        <button class:on={tab === 'timeline'} onclick={() => (tab = 'timeline')}>Timeline</button>
        <button class:on={tab === 'ask'} onclick={() => (tab = 'ask')}>✦ Agent</button>
        <button class:on={tab === 'health'} onclick={() => (tab = 'health')}>Health{#if healthCount}<span class="badge">{healthCount}</span>{/if}</button>
      </div>
      {#if tab === 'space' && view}
        <nav>
          {#each view.crumbs as c, i (c.id)}
            {#if i > 0}<span class="sep">›</span>{/if}
            <button class:cur={i === view.crumbs.length - 1} onclick={() => openDir(c.id)}><span class:pvt={privacy.on && i > 0}>{i > 0 ? pv(c.name) : c.name}</span></button>
          {/each}
        </nav>
        <div class="tot">{fmtBytes(total)} · {fmtCount(view.node.files)} files</div>
      {:else}
        <nav></nav>
        {#if tab === 'map' && graphData}
          <button class="rebuild" disabled={graphLoading} onclick={loadGraph}>{graphLoading ? 'Updating…' : '↻ Refresh map'}</button>
        {/if}
      {/if}
    </header>
    {#if tab === 'ask'}
      <div class="body single">
        <AskView
          {settings}
          onenable={() => { settings.ask_ok = true; saveSettings(); }}
          onbackend={(b) => { settings.ask_backend = b; saveSettings(); }}
        />
      </div>
    {:else if tab === 'projects'}
      <div class="body single">
        <ProjectsView onspace={openSpace} />
      </div>
    {:else if tab === 'timeline'}
      <div class="body single">
        <TimelineView onspace={openSpace} onreveal={(p) => invoke('reveal', { path: p })} />
      </div>
    {:else if tab === 'health'}
      <div class="body single">
        <HealthView
          oncount={(n) => (healthCount = n)}
          onscan={(letter) => scan(letter)}
          ongo={(where, target) => {
            if (where === 'backups') showBackups();
            else if (where === 'cleanup') tab = 'cleanup';
            else if (where === 'space') { const s = scanFor(target); if (s) openDrive(s); }
          }}
        />
      </div>
    {:else if tab === 'cleanup'}
      <div class="body single">
        <CleanupView onspace={openSpace} onreveal={(p) => invoke('reveal', { path: p })} onchanged={() => { graphData = null; }} />
      </div>
    {:else if tab === 'backups'}
      {#if backupData}
        <div class="body single">
          <BackupView report={backupData} onspace={openSpace} onreveal={(p) => invoke('reveal', { path: p })} />
        </div>
      {:else}
        <div class="empty"><h2>Reading your backups…</h2></div>
      {/if}
    {:else if tab === 'map'}
      {#if graphData}
        <div class="body">
          {#key graphData}
            <GraphView data={graphData} onspace={openSpace} onreveal={(p) => invoke('reveal', { path: p })} onchanged={loadGraph} />
          {/key}
        </div>
      {:else}
        <div class="empty">
          <img src="/icon.png" alt="" />
          {#if graphLoading}
            <h2>Drawing your map…</h2>
            <p>Reading drives, projects, games and apps.</p>
          {:else}
            <h2>Map your PC</h2>
            <p>Scan a drive on the left first. The map fills in as you scan more drives.</p>
          {/if}
        </div>
      {/if}
    {:else if view}
      <div class="body">
        <section class="map">
          {#key view.node.id}
            <Treemap node={view.node} onopen={openDir} onhover={(d) => (hover = d)} hide={privacy.on} />
          {/key}
        </section>
        <section class="list">
          <h3>Biggest here</h3>
          <ul>
            {#each kids as k (k.kind + (k.id ?? k.path ?? k.name))}
              <li class:clickable={k.kind === 'dir'}>
                <button
                  disabled={k.kind !== 'dir'}
                  onclick={() => k.id && openDir(k.id)}
                  onmouseenter={() => (hover = k)}
                  onmouseleave={() => (hover = null)}
                >
                  <span class="ico {k.kind}"></span>
                  <span class="nm" class:pvt={privacy.on && k.kind !== 'other' && k.kind !== 'hidden'}>{k.kind === 'other' || k.kind === 'hidden' ? k.name : pv(k.name)}</span>
                  <span class="sz">{fmtBytes(k.size)}</span>
                  <span class="pbar"><span style="width:{total ? (k.size / total) * 100 : 0}%"></span></span>
                </button>
                {#if k.path}
                  <button class="rv" title="Show in Explorer" onclick={() => invoke('reveal', { path: k.path })}>↗</button>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      </div>
      <footer>
        {#if info}
          <b class:pvt={privacy.on && info.kind !== 'other' && info.kind !== 'hidden'}>{info.kind === 'other' || info.kind === 'hidden' ? info.name : pv(info.name)}</b>
          <span>{fmtBytes(info.size)}</span>
          {#if info.kind === 'dir'}<span>{fmtCount(info.files)} files</span>{/if}
          {#if info.newest}<span>last changed {fmtDate(info.newest)} ({fmtAgo(info.newest)})</span>{/if}
          {#if info.kind === 'hidden'}<span>Windows, page file, restore points and space this scan can't account for</span>{/if}
          {#if info.kind === 'other'}<span>small files and folders grouped together</span>{/if}
          {#if info.denied && info.kind === 'dir'}<span class="warn">access denied</span>{/if}
          {#if info.path}<span class="path" class:pvt={privacy.on}>{pv(info.path)}</span>{/if}
        {/if}
      </footer>
    {:else}
      <div class="empty">
        <img src="/icon.png" alt="" />
        <h2>Map your PC</h2>
        <p>Pick a drive on the left and press <b>Scan</b>.</p>
      </div>
    {/if}
  </main>
</div>
