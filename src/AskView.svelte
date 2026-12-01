<script module>
  // the conversation survives switching tabs (the window keeps it until you start a new one)
  let saved = [];
  let savedActs = {};
</script>

<script>
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import { privacy, pv } from './privacy.svelte.js';

  let { settings, onenable, onbackend } = $props();

  let status = $state(null);
  let msgs = $state(saved);
  let q = $state('');
  let busy = $state(false);
  let live = $state([]); // tools used while answering
  let error = $state('');
  let keyInput = $state('');
  let showSetup = $state(false);
  let scroller;
  // action cards: id -> proposal (kept live by "agent-action" events)
  let acts = $state(savedActs);
  let actBusy = $state({});
  let actErr = $state({});
  let locs = $state(null);
  let hb = $state(null); // handbook text while editing
  let hbErr = $state('');

  const SUGGEST = [
    'Set up a new project called …',
    'Push everything that isn\'t on GitHub yet',
    'What can I delete or archive to free up 50 GB?',
    'What changed on my PC this week?',
    'Is everything important backed up?',
    'What are the biggest games and when did I last play them?',
  ];
  const TOOL_LABEL = {
    overview: 'Looked at the overview', find: 'Searched for', folder: 'Opened', health: 'Ran health checks',
    projects: 'Read project cards', apps_and_games: 'Listed apps and games', cleanup_suggestions: 'Read cleanup suggestions',
    backups: 'Checked backups', changes: 'Checked recent changes',
    project_locations: 'Checked where projects go', propose_new_project: 'Proposed a new project',
    propose_push_repos: 'Proposed pushing repos', recent_actions: 'Checked recent actions',
  };
  const stepText = (s) => {
    const base = TOOL_LABEL[s.tool] ?? s.tool;
    if (s.tool === 'find') return `${base} “${s.input?.query ?? ''}”`;
    if (s.tool === 'folder') return `${base} ${s.input?.path ?? ''}`;
    if (s.tool === 'changes') return `${base} (${s.input?.days ?? 7} days)`;
    if (s.tool === 'apps_and_games' && s.input?.query) return `${base} matching “${s.input.query}”`;
    return base;
  };

  const usingNow = $derived.by(() => {
    if (!status) return '';
    const b = settings?.ask_backend ?? 'auto';
    if (b === 'claude_code' || (b === 'auto' && status.claude_code)) return status.claude_code ? 'Claude Code (your Claude login)' : 'Claude Code (not installed)';
    return status.api_key ? `Anthropic API (${status.model})` : 'Anthropic API (no key yet)';
  });
  const ready = $derived(!!status && (((settings?.ask_backend ?? 'auto') !== 'api' && status.claude_code) || (((settings?.ask_backend ?? 'auto') !== 'claude_code') && !!status.api_key)));

  async function refreshStatus() {
    try { status = await invoke('ask_status'); } catch (e) { error = String(e); }
  }

  async function saveKey(clear = false) {
    error = '';
    try { status = await invoke('ask_set_key', { key: clear ? '' : keyInput }); keyInput = ''; }
    catch (e) { error = String(e); }
  }

  async function send(text = q) {
    const question = text.trim();
    if (!question || busy) return;
    if (question.endsWith('…')) { q = question.slice(0, -1); return; } // a suggestion to finish typing
    const t0 = Date.now() / 1000 - 2;
    error = '';
    q = '';
    msgs = saved = [...msgs, { role: 'user', text: question }];
    busy = true;
    live = [];
    await scrollDown();
    try {
      const a = await invoke('ask_question', { question });
      const cards = await newCards(t0);
      msgs = saved = [...msgs, { role: 'claude', ...a, cards }];
    } catch (e) {
      msgs = saved = [...msgs, { role: 'error', text: String(e) }];
    }
    busy = false;
    await scrollDown();
  }

  // proposals Claude made while answering (created after the question was sent)
  async function newCards(t0) {
    try {
      const list = await invoke('agent_actions');
      const fresh = list.filter((p) => p.created >= t0 && p.status === 'pending').reverse();
      for (const p of fresh) acts[p.id] = p;
      savedActs = acts;
      if (fresh.some((p) => p.kind === 'new_project')) loadLocs();
      return fresh.map((p) => p.id);
    } catch { return []; }
  }
  async function loadLocs() {
    try { locs = await invoke('agent_locations'); } catch {}
  }
  async function act(cmd, id, extra = {}) {
    actBusy[id] = true; actErr[id] = '';
    try { acts[id] = await invoke(cmd, { id, ...extra }); savedActs = acts; }
    catch (e) { actErr[id] = String(e); }
    actBusy[id] = false;
  }
  const STATUS = { pending: 'Waiting for you', running: 'Working…', done: 'Done', failed: 'Failed', dismissed: 'Dismissed', undone: 'Undone' };
  function locOptions(p) {
    const cur = p.params.location;
    const opts = [];
    if (locs) {
      opts.push({ v: locs.projects_folder, l: 'Projects (top level)' });
      for (const c of locs.category_folders) opts.push({ v: c.path, l: `Projects › ${c.name}` });
    }
    if (!opts.some((o) => o.v.toLowerCase() === String(cur).toLowerCase())) opts.push({ v: cur, l: cur });
    return opts;
  }
  function openLink(l) {
    if (l.url) invoke('open_url', { url: l.url });
    else if (l.path) invoke('open_path', { path: l.path });
  }
  async function editHandbook() {
    hbErr = '';
    try { hb = await invoke('agent_handbook'); } catch (e) { hbErr = String(e); }
  }
  async function saveHandbook() {
    hbErr = '';
    try { await invoke('agent_save_handbook', { text: hb }); hb = null; } catch (e) { hbErr = String(e); }
  }

  async function reset() {
    await invoke('ask_new');
    msgs = saved = [];
    acts = savedActs = {};
  }

  async function scrollDown() {
    await tick();
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  // --- tiny, safe markdown: escape first, then a few patterns
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  // in plain text a path ends at the first space (paths with spaces are linked when Claude puts them in `code`)
  const PATH = /\b[A-Z]:\\[^\s<>"|*?`]*/g;
  const pathLink = (p) => `<a class="path" data-path="${p}" title="Show in Explorer">${p}</a>`;
  // split on `code` spans; paths become links in both, **bold** only outside code
  function inline(s) {
    return s
      .split(/(`[^`]+`)/)
      .map((part) => {
        if (part.startsWith('`') && part.endsWith('`') && part.length > 1) {
          const c = esc(part.slice(1, -1));
          // a whole code span that is a path (spaces allowed) is one link
          return /^[A-Z]:\\/.test(c) ? `<code>${pathLink(c)}</code>` : `<code>${c}</code>`;
        }
        return linkPaths(esc(part)).replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>');
      })
      .join('');
  }
  function linkPaths(h) {
    return h.replace(PATH, (p) => {
      const clean = p.replace(/[.,;:)\]]+$/, '');
      return pathLink(clean) + p.slice(clean.length);
    });
  }
  function md(text) {
    const lines = (text ?? '').split(/\r?\n/);
    let out = '', list = null;
    const close = () => { if (list) { out += `</${list}>`; list = null; } };
    for (const raw of lines) {
      const l = raw.trimEnd();
      let m;
      if ((m = l.match(/^\s*[-*•]\s+(.*)/))) { if (list !== 'ul') { close(); out += '<ul>'; list = 'ul'; } out += `<li>${inline(m[1])}</li>`; }
      else if ((m = l.match(/^\s*\d+[.)]\s+(.*)/))) { if (list !== 'ol') { close(); out += '<ol>'; list = 'ol'; } out += `<li>${inline(m[1])}</li>`; }
      else if ((m = l.match(/^#{1,6}\s+(.*)/))) { close(); out += `<h4>${inline(m[1])}</h4>`; }
      else if (/^\s*\|/.test(l)) { close(); out += `<div class="tbl">${inline(l)}</div>`; }
      else if (!l.trim()) { close(); }
      else { close(); out += `<p>${inline(l)}</p>`; }
    }
    close();
    return out;
  }
  function clickAnswer(e) {
    const a = e.target.closest?.('a.path');
    if (a) { e.preventDefault(); invoke('reveal', { path: a.dataset.path }).catch(() => invoke('open_path', { path: a.dataset.path })); }
  }

  onMount(() => {
    refreshStatus();
    let un;
    listen('ask-step', (e) => { live = [...live, e.payload]; scrollDown(); }).then((f) => (un = f));
    let un2;
    listen('agent-action', (e) => { if (acts[e.payload.id]) { acts[e.payload.id] = e.payload; savedActs = acts; } }).then((f) => (un2 = f));
    // cards may have changed while this tab was closed
    invoke('agent_actions').then((list) => { for (const p of list) if (acts[p.id]) acts[p.id] = p; savedActs = acts; }).catch(() => {});
    if (Object.values(acts).some((p) => p.kind === 'new_project')) loadLocs();
    scrollDown();
    return () => { un?.(); un2?.(); };
  });
</script>

<div class="av">
  {#if settings && !settings.ask_ok}
    <div class="intro card">
      <h1>PC Agent</h1>
      <p>Talk to Claude about your PC: ask questions (<i>“what can I delete to free 50 GB?”</i>, <i>“is everything backed up?”</i>) or have it do things (<i>“set up a new project called Trailhead”</i>, <i>“push everything that isn't on GitHub”</i>).</p>
      <h3>What Claude sees</h3>
      <ul>
        <li>Only what Cartographer already knows: <b>folder, file, app and game names, paths, sizes and dates</b>, plus your projects' git status.</li>
        <li><b>Never the contents of your files.</b> Claude looks things up with a few read-only tools, and every answer lists what it looked at.</li>
        <li>Nothing is sent until you ask a question. Claude <b>can't change anything by itself</b>: when you ask for something, it shows a card with the exact steps, and Cartographer does them only when you press <b>Approve</b>.</li>
        <li>It also reads your <b>handbook</b>: a short note on how your PC is organized, which you can edit any time.</li>
      </ul>
      <h3>How it connects</h3>
      <p>{status?.claude_code ? 'Claude Code is installed, so Cartographer uses your Claude login (no API key, nothing extra to pay).' : 'Claude Code isn\'t installed, so you\'ll need an Anthropic API key (billed per question on your API account).'}</p>
      <button class="primary" onclick={onenable}>Turn on the PC Agent</button>
    </div>
  {:else}
    <div class="top">
      <div>
        <h1>PC Agent</h1>
        <p class="using">Using {usingNow} · <button class="link" onclick={() => (showSetup = !showSetup)}>{showSetup ? 'hide settings' : 'settings'}</button> · <button class="link" onclick={editHandbook}>handbook</button></p>
      </div>
      {#if msgs.length}<button class="ghost" onclick={reset} disabled={busy}>New conversation</button>{/if}
    </div>

    {#if hb !== null}
      <div class="setup card hbk">
        <div class="row"><b>Handbook</b><span class="mut small">How your PC is organized and your rules. Claude reads this at the start of every conversation.</span></div>
        <textarea rows="16" bind:value={hb} spellcheck="false"></textarea>
        {#if hbErr}<div class="errbar">{hbErr}</div>{/if}
        <div class="row"><button class="primary" onclick={saveHandbook}>Save</button><button class="ghost" onclick={() => (hb = null)}>Cancel</button></div>
      </div>
    {/if}

    {#if showSetup || (status && !ready)}
      <div class="setup card">
        <label>Connect with
          <select value={settings.ask_backend} onchange={(e) => onbackend?.(e.currentTarget.value)}>
            <option value="auto">Automatic (Claude Code if installed, else API key)</option>
            <option value="claude_code">Claude Code (your Claude login)</option>
            <option value="api">Anthropic API key</option>
          </select>
        </label>
        <div class="row">
          <span class="lbl">Claude Code</span>
          <span class={status?.claude_code ? 'ok' : 'mut'}>{status?.claude_code ? '✓ installed' : 'not installed'}</span>
          {#if status?.claude_code}<span class="mut small">If answers fail with a sign-in error, run <code>claude</code> once in a terminal and log in.</span>{/if}
        </div>
        <div class="row">
          <span class="lbl">API key</span>
          {#if status?.api_key}
            <span class="ok">✓ {status.api_key}</span>
            <button class="ghost" onclick={() => saveKey(true)}>Remove</button>
          {:else}
            <input type="password" placeholder="sk-ant-…" bind:value={keyInput} autocomplete="off" spellcheck="false" />
            <button class="ghost" disabled={!keyInput.trim()} onclick={() => saveKey()}>Save</button>
          {/if}
          <span class="mut small">Stored encrypted for your Windows account. Uses {status?.model ?? 'Claude'}, roughly a few cents per question.</span>
        </div>
        <div class="row">
          <span class="lbl">GitHub</span>
          {#if status?.github?.login}
            <span class="ok">✓ signed in as {status.github.login}</span>
          {:else if status?.github?.installed}
            <span class="mut">GitHub CLI installed, not signed in</span>
            <span class="mut small">Run <code>gh auth login</code> once in a terminal so the agent can create repos.</span>
          {:else}
            <span class="mut">GitHub CLI not installed</span>
            <span class="mut small">Needed for creating repos: <code>winget install GitHub.cli</code>, then <code>gh auth login</code>.</span>
          {/if}
        </div>
      </div>
    {/if}

    <div class="chat" bind:this={scroller}>
      {#if !msgs.length}
        <div class="empty">
          <p>Try one of these:</p>
          <div class="sugs">
            {#each SUGGEST as s (s)}<button onclick={() => send(s)} disabled={busy || !ready}>{s}</button>{/each}
          </div>
        </div>
      {/if}
      {#each msgs as m, i (i)}
        {#if m.role === 'user'}
          <div class="q" class:pvt={privacy.on}>{pv(m.text)}</div>
        {:else if m.role === 'error'}
          <div class="a err">{m.text}</div>
        {:else}
          <div class="a">
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
            <div class="md" class:pvt={privacy.on} onclick={clickAnswer}>{@html privacy.on ? md(pv(m.text)) : md(m.text)}</div>
            {#each m.cards ?? [] as id (id)}
              {@const p = acts[id]}
              {#if p}
                <div class="actcard {p.status}">
                  <div class="acth"><b class:pvt={privacy.on}>{privacy.on ? pv(p.title) : p.title}</b><span class="st">{STATUS[p.status] ?? p.status}</span></div>
                  {#if p.status === 'pending'}
                    {#if p.kind === 'new_project'}
                      <label class="loc">Location
                        <select value={p.params.location} disabled={actBusy[id]} onchange={(e) => act('agent_relocate', id, { location: e.currentTarget.value })}>
                          {#each locOptions(p) as o (o.v)}<option value={o.v}>{o.l}</option>{/each}
                        </select>
                      </label>
                    {/if}
                    <ol class="plan" class:pvt={privacy.on}>{#each p.plan as s, j (j)}<li>{privacy.on ? pv(s) : s}</li>{/each}</ol>
                  {/if}
                  {#if p.warnings?.length && p.status === 'pending'}
                    <ul class="warn" class:pvt={privacy.on}>{#each p.warnings as w, j (j)}<li>{privacy.on ? pv(w) : w}</li>{/each}</ul>
                  {/if}
                  {#if p.steps?.length}
                    <ul class="log" class:pvt={privacy.on}>
                      {#each p.steps as s, j (j)}<li class:bad={!s.ok}><span>{s.ok ? '✓' : '✗'}</span> {privacy.on ? pv(s.text) : s.text}{#if s.detail}<pre>{s.detail}</pre>{/if}</li>{/each}
                      {#if p.status === 'running'}<li class="mut"><span class="spin sm"></span> working…</li>{/if}
                    </ul>
                  {/if}
                  {#if p.result && p.status !== 'pending'}<p class="res" class:pvt={privacy.on}>{privacy.on ? pv(p.result) : p.result}</p>{/if}
                  {#if actErr[id]}<div class="errbar">{actErr[id]}</div>{/if}
                  <div class="acts">
                    {#if p.status === 'pending'}
                      <button class="primary" disabled={actBusy[id]} onclick={() => act('agent_approve', id)}>{actBusy[id] ? 'Working…' : 'Approve'}</button>
                      <button class="ghost" disabled={actBusy[id]} onclick={() => act('agent_dismiss', id)}>Dismiss</button>
                    {/if}
                    {#each p.links ?? [] as l (l.label)}<button class="ghost" onclick={() => openLink(l)}>{l.label}</button>{/each}
                    {#if p.can_undo && (p.status === 'done' || p.status === 'failed')}
                      <button class="ghost" disabled={actBusy[id]} onclick={() => act('agent_undo', id)} title="Moves the new folder to the Recycle Bin (only if you haven't worked in it yet)">Undo</button>
                    {/if}
                  </div>
                </div>
              {/if}
            {/each}
            <details class="meta">
              <summary>
                via {m.via} · {m.seconds.toFixed(0)} s · looked at {m.steps.length} thing{m.steps.length === 1 ? '' : 's'}{m.cost_usd != null ? ` · ≈ $${m.cost_usd.toFixed(2)}` : ''}
              </summary>
              <ul>
                {#each m.steps as s, j (j)}<li class:pvt={privacy.on}>{privacy.on ? pv(stepText(s)) : stepText(s)}</li>{/each}
                {#if !m.steps.length}<li>Answered without looking anything up.</li>{/if}
              </ul>
            </details>
          </div>
        {/if}
      {/each}
      {#if busy}
        <div class="a thinking">
          <div class="spin"></div>
          <div>
            <b>Claude is looking…</b>
            {#each live as s, j (j)}<span class:pvt={privacy.on}>{privacy.on ? pv(stepText(s)) : stepText(s)}</span>{/each}
          </div>
        </div>
      {/if}
    </div>

    {#if error}<div class="errbar">{error}</div>{/if}
    <form class="composer" onsubmit={(e) => { e.preventDefault(); send(); }}>
      <textarea
        rows="2"
        placeholder={ready ? 'Ask about your PC, or ask it to do something…' : 'Connect Claude in settings first'}
        bind:value={q}
        disabled={!ready}
        onkeydown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}
      ></textarea>
      <button class="primary" type="submit" disabled={busy || !ready || !q.trim()}>{busy ? '…' : 'Ask'}</button>
    </form>
    <p class="foot">Claude sees names, paths, sizes and dates from your index, never file contents. It can only propose changes; nothing happens until you press Approve.</p>
  {/if}
</div>

<style>
  .av { grid-column: 1 / -1; display: flex; flex-direction: column; min-height: 0; padding: 22px 28px 14px; gap: 12px; }
  h1 { margin: 0 0 4px; font-size: 22px; }
  .card { border: 1px solid var(--line); border-radius: 12px; background: var(--panel2); padding: 16px 18px; }
  .intro { max-width: 720px; overflow-y: auto; }
  .intro p, .intro li { font-size: 13.5px; color: #c4cfde; line-height: 1.55; }
  .intro h3 { margin: 16px 0 4px; font-size: 12px; text-transform: uppercase; letter-spacing: 1px; color: var(--muted); }
  .intro ul { margin: 0; padding-left: 18px; }
  .primary { padding: 8px 16px; border-radius: 9px; background: #12302f; border: 1px solid var(--accent); color: var(--accent); font-weight: 600; font-size: 13px; }
  .primary:disabled { opacity: 0.45; }
  .intro .primary { margin-top: 14px; }
  .ghost { padding: 5px 11px; border-radius: 8px; border: 1px solid var(--line); color: var(--accent); font-size: 12.5px; }
  .ghost:disabled { opacity: 0.4; }
  .top { display: flex; justify-content: space-between; align-items: flex-end; }
  .using { margin: 0; font-size: 12.5px; color: var(--muted); }
  .link { color: var(--accent); font-size: 12.5px; }
  .setup { display: flex; flex-direction: column; gap: 10px; font-size: 13px; }
  .setup select, .setup input { background: var(--bg); border: 1px solid var(--line); border-radius: 8px; color: var(--text); padding: 5px 9px; font-size: 12.5px; margin-left: 8px; }
  .setup input { width: 260px; margin-left: 0; }
  .row { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
  .lbl { width: 86px; color: var(--muted); font-size: 12px; }
  .ok { color: #5eead4; }
  .mut { color: var(--muted); }
  .small { font-size: 11.5px; }
  code { background: #172131; padding: 1px 5px; border-radius: 4px; font-size: 12px; }
  .chat { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 12px; padding: 4px 2px; }
  .empty p { color: var(--muted); font-size: 13px; margin: 6px 0 10px; }
  .sugs { display: flex; flex-wrap: wrap; gap: 8px; }
  .sugs button { padding: 7px 12px; border-radius: 99px; border: 1px solid var(--line); background: var(--panel2); color: #c4cfde; font-size: 12.5px; text-align: left; }
  .sugs button:hover:not(:disabled) { border-color: var(--accent); color: var(--accent); }
  .q { align-self: flex-end; max-width: 75%; background: #12302f; border: 1px solid #1d4a47; border-radius: 12px 12px 3px 12px; padding: 9px 13px; font-size: 13.5px; white-space: pre-wrap; }
  .a { align-self: flex-start; max-width: 88%; background: var(--panel2); border: 1px solid var(--line); border-radius: 12px 12px 12px 3px; padding: 10px 14px; font-size: 13.5px; line-height: 1.55; }
  .a.err { border-color: #6b2229; background: #2a1215; color: #fca5a5; }
  .md :global(p) { margin: 0 0 8px; }
  .md :global(p:last-child) { margin-bottom: 0; }
  .md :global(ul), .md :global(ol) { margin: 2px 0 8px; padding-left: 20px; }
  .md :global(li) { margin: 2px 0; }
  .md :global(h4) { margin: 10px 0 4px; font-size: 13.5px; }
  .md :global(.tbl) { font-family: ui-monospace, Consolas, monospace; font-size: 12px; white-space: pre; overflow-x: auto; color: #c4cfde; }
  .md :global(a.path) { color: var(--accent); cursor: pointer; text-decoration: underline dotted; word-break: break-all; }
  .meta { margin-top: 8px; font-size: 11.5px; color: var(--muted); }
  .meta summary { cursor: pointer; }
  .meta ul { margin: 4px 0 0; padding-left: 18px; }
  .thinking { display: flex; gap: 10px; align-items: flex-start; }
  .thinking div { display: flex; flex-direction: column; gap: 2px; font-size: 12.5px; }
  .thinking span { color: var(--muted); font-size: 12px; }
  .spin { width: 15px; height: 15px; margin-top: 2px; border-radius: 50%; border: 2px solid #1d4a47; border-top-color: var(--accent); animation: spin 0.8s linear infinite; flex: none; }
  .errbar { padding: 8px 12px; border-radius: 8px; background: #2a1215; border: 1px solid #6b2229; color: #fca5a5; font-size: 12.5px; }
  .composer { display: flex; gap: 10px; align-items: stretch; }
  .composer textarea { flex: 1; resize: none; background: var(--panel2); border: 1px solid var(--line); border-radius: 10px; color: var(--text); padding: 9px 12px; font: inherit; font-size: 13.5px; }
  .composer textarea:focus { outline: none; border-color: #2c3b52; }
  .foot { margin: 0; font-size: 11.5px; color: var(--muted); }
  .hbk textarea { width: 100%; box-sizing: border-box; resize: vertical; background: var(--bg); border: 1px solid var(--line); border-radius: 8px; color: var(--text); padding: 9px 11px; font: 12.5px/1.5 ui-monospace, Consolas, monospace; }
  .actcard { margin-top: 10px; border: 1px solid #1d4a47; background: #0f1f24; border-radius: 10px; padding: 11px 13px; display: flex; flex-direction: column; gap: 8px; }
  .actcard.done { border-color: #1f5a3a; }
  .actcard.failed { border-color: #6b2229; }
  .actcard.dismissed, .actcard.undone { opacity: 0.65; }
  .acth { display: flex; justify-content: space-between; gap: 12px; align-items: baseline; }
  .acth .st { font-size: 11.5px; color: var(--muted); white-space: nowrap; }
  .actcard.pending .st { color: #fbbf24; }
  .actcard.done .st { color: #5eead4; }
  .actcard.failed .st { color: #fca5a5; }
  .loc { font-size: 12.5px; color: var(--muted); display: flex; align-items: center; gap: 8px; }
  .loc select { background: var(--bg); border: 1px solid var(--line); border-radius: 8px; color: var(--text); padding: 4px 8px; font-size: 12.5px; max-width: 100%; }
  .plan, .warn, .log { margin: 0; padding-left: 20px; font-size: 12.5px; }
  .plan li, .log li { margin: 2px 0; word-break: break-word; }
  .warn { color: #fbbf24; }
  .log { list-style: none; padding-left: 0; }
  .log li span { display: inline-block; width: 14px; color: #5eead4; }
  .log li.bad, .log li.bad span { color: #fca5a5; }
  .log pre { margin: 3px 0 3px 16px; white-space: pre-wrap; font-size: 11.5px; color: var(--muted); }
  .res { margin: 0; font-size: 12.5px; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .spin.sm { display: inline-block; width: 10px; height: 10px; border-width: 2px; margin: 0 2px -1px 0; vertical-align: middle; }
</style>
