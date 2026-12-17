'use strict';
(() => {
  const $ = id => document.getElementById(id);
  const html = document.documentElement;
  const app = $('app');
  const workbench = $('workbench');
  const announcer = $('announcer');
  const dialog = $('approvalDialog');
  const FAMILIES = ['relay', 'ion', 'pulsar', 'phosphor'];
  const TASKS = ['question', 'coding', 'goal'];
  const params = new URLSearchParams(location.protocol === 'file:' ? location.hash.slice(1) : location.search);
  const narrowQuery = matchMedia('(max-width: 1000px)');
  const lightQuery = matchMedia('(prefers-color-scheme: light)');
  const reducedQuery = matchMedia('(prefers-reduced-motion: reduce)');

  const state = {
    task: TASKS.includes(params.get('task')) ? params.get('task') : 'coding',
    question: { phase: 'ready', prompt: '', answer: '', events: [] },
    coding: { decision: 'pending', file: 'config', extras: [] },
    goal: { phase: 'blocked', inspecting: false, extras: [] },
    layout: { left: true, right: true, leftW: 264, rightW: 388 },
    theme: {
      family: FAMILIES.includes(params.get('family')) ? params.get('family') : 'relay',
      appearance: ['dark', 'light', 'system'].includes(params.get('appearance')) ? params.get('appearance') : 'dark',
      motion: ['expressive', 'calm'].includes(params.get('motion')) ? params.get('motion') : 'expressive',
      reduce: params.get('reduced') === '1',
    },
  };
  let streamTimer = null;

  const SCENARIOS = {
    question: { title: 'How long do we cache tide readings?', kicker: 'Question' },
    coding: { title: 'Keep tide readings fresh', kicker: 'Code review' },
    goal: { title: 'Verify the cache change', kicker: 'Agent goal' },
  };

  function announce(text) { announcer.textContent = text; }

  function ph(name, cls) {
    const s = document.createElement('span');
    s.className = 'ph ph-' + name + (cls ? ' ' + cls : '');
    s.setAttribute('aria-hidden', 'true');
    return s;
  }
  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function btn(id, cls, label, iconName) {
    const b = el('button', cls);
    b.type = 'button';
    if (id) b.id = id;
    if (iconName) b.append(ph(iconName));
    b.append(el('span', null, label));
    return b;
  }

  /* ---------- status ---------- */
  function statusFor(task) {
    if (task === 'question') {
      if (state.question.phase === 'streaming') return { text: 'Answering', icon: 'circle-notch', tone: 'live' };
      if (state.question.phase === 'answered') return { text: 'Answered', icon: 'check', tone: 'info' };
      return { text: 'Ready', icon: 'clock', tone: 'idle' };
    }
    if (task === 'coding') {
      if (state.coding.decision === 'approved') return { text: 'Edit simulated', icon: 'check-circle', tone: 'ok' };
      if (state.coding.decision === 'denied') return { text: 'Denied', icon: 'x-circle', tone: 'danger' };
      return { text: 'Pending approval', icon: 'clock', tone: 'warn' };
    }
    if (state.goal.phase === 'complete') return { text: 'Goal complete', icon: 'check-circle', tone: 'ok' };
    if (state.goal.phase === 'ready') return { text: 'Ready to verify', icon: 'arrow-right', tone: 'info' };
    return { text: 'Blocked', icon: 'warning', tone: 'warn' };
  }

  function decisionCopy() {
    const d = state.coding.decision;
    if (d === 'denied') return { tone: 'danger', icon: 'x-circle', text: 'Request denied. Both files are unchanged.' };
    if (d === 'approved') return { tone: 'ok', icon: 'check-circle', text: 'Approved once. Both changes applied in the simulation.' };
    return { tone: 'idle', icon: 'clock', text: 'Waiting for your decision. No edits yet.' };
  }

  /* ---------- theme and motion ---------- */
  function resolvedAppearance() {
    return state.theme.appearance === 'light' || (state.theme.appearance === 'system' && lightQuery.matches) ? 'light' : 'dark';
  }
  function effectiveReduced() { return state.theme.reduce || reducedQuery.matches; }

  function applyTheme() {
    html.dataset.family = state.theme.family;
    html.dataset.motion = state.theme.motion;
    html.dataset.resolved = resolvedAppearance();
    html.dataset.reduced = String(effectiveReduced());
    for (const b of document.querySelectorAll('.pal-btn')) b.setAttribute('aria-pressed', String(b.dataset.family === state.theme.family));
    for (const b of document.querySelectorAll('[data-appearance]')) b.setAttribute('aria-pressed', String(b.dataset.appearance === state.theme.appearance));
    for (const b of document.querySelectorAll('[data-motion]')) b.setAttribute('aria-pressed', String(b.dataset.motion === state.theme.motion));
    $('reduceToggle').checked = state.theme.reduce;
    const light = resolvedAppearance() === 'light';
    $('appearanceIcon').className = 'ph ' + (light ? 'ph-moon' : 'ph-sun');
    $('appearanceToggle').title = 'Appearance: ' + resolvedAppearance() + ' (click for ' + (light ? 'dark' : 'light') + ')';
    $('sysMotion').lastElementChild.textContent = reducedQuery.matches ? 'reduce' : 'no-preference';
  }

  /* ---------- layout ---------- */
  function applyLayout() {
    app.classList.toggle('no-left', !state.layout.left);
    app.classList.toggle('no-right', !state.layout.right);
    $('toggleLeft').setAttribute('aria-expanded', String(state.layout.left));
    $('toggleRight').setAttribute('aria-expanded', String(state.layout.right));
    $('sidebar').inert = !state.layout.left;
    $('inspector').inert = !state.layout.right;
    if (state.layout.left) workbench.style.setProperty('--left-w', state.layout.leftW + 'px');
    else workbench.style.removeProperty('--left-w');
    if (state.layout.right) workbench.style.setProperty('--right-w', state.layout.rightW + 'px');
    else workbench.style.removeProperty('--right-w');
    document.querySelector('[data-resize="left"]').setAttribute('aria-valuenow', String(state.layout.leftW));
    document.querySelector('[data-resize="right"]').setAttribute('aria-valuenow', String(state.layout.rightW));
  }

  function togglePanel(side) {
    const next = !state.layout[side];
    if (narrowQuery.matches && next) state.layout[side === 'left' ? 'right' : 'left'] = false;
    state.layout[side] = next;
    applyLayout();
    announce(side === 'left' ? (next ? 'Projects panel shown' : 'Projects panel hidden') : (next ? 'Inspector shown' : 'Inspector hidden'));
  }

  function initResizer(handle) {
    const side = handle.dataset.resize;
    const min = Number(handle.getAttribute('aria-valuemin'));
    const max = Number(handle.getAttribute('aria-valuemax'));
    const keyFor = side === 'left' ? 'leftW' : 'rightW';
    const setWidth = w => {
      const clamped = Math.max(min, Math.min(max, Math.round(w)));
      state.layout[keyFor] = clamped;
      workbench.style.setProperty(side === 'left' ? '--left-w' : '--right-w', clamped + 'px');
      handle.setAttribute('aria-valuenow', String(clamped));
    };
    handle.addEventListener('pointerdown', e => {
      if (e.button !== 0 || !state.layout[side]) return;
      e.preventDefault();
      handle.setPointerCapture(e.pointerId);
      app.classList.add('resizing');
      const startX = e.clientX;
      const startW = state.layout[keyFor];
      const move = ev => {
        const dx = ev.clientX - startX;
        setWidth(side === 'left' ? startW + dx : startW - dx);
      };
      const up = ev => {
        handle.removeEventListener('pointermove', move);
        app.classList.remove('resizing');
        if (handle.hasPointerCapture(ev.pointerId)) handle.releasePointerCapture(ev.pointerId);
      };
      handle.addEventListener('pointermove', move);
      handle.addEventListener('pointerup', up, { once: true });
      handle.addEventListener('pointercancel', up, { once: true });
    });
    handle.addEventListener('keydown', e => {
      if (!state.layout[side]) return;
      const current = state.layout[keyFor];
      let next = null;
      if (e.key === 'ArrowLeft') next = side === 'left' ? current - 16 : current + 16;
      else if (e.key === 'ArrowRight') next = side === 'left' ? current + 16 : current - 16;
      else if (e.key === 'Home') next = min;
      else if (e.key === 'End') next = max;
      if (next == null) return;
      e.preventDefault();
      setWidth(next);
    });
  }

  /* ---------- activity + extras ---------- */
  function buildActivity(events) {
    const details = el('details', 'activity');
    details.id = 'activity';
    const summary = el('summary');
    summary.append(ph('caret-right'), el('span', null, 'Activity · ' + events.length + ' events'));
    details.append(summary);
    const list = el('ol', 'activity-events');
    list.id = 'events';
    for (const event of events) {
      const item = el('li');
      item.append(ph(event.icon || 'check'), el('span', null, event.text));
      list.append(item);
    }
    details.append(list);
    return details;
  }

  function extrasFor(task) {
    const out = [];
    const extras = state[task].extras || [];
    for (const text of extras) {
      const card = el('section', 'prompt-card');
      card.append(el('p', 'prompt-kicker', 'You'), el('h2', 'prompt-title', text));
      out.push(card);
    }
    if (extras.length) {
      const note = el('section', 'answer-card');
      note.append(el('p', 'hint', 'Local fixture: follow-up questions are noted here but no model is called. Use the task actions in this view.'));
      out.push(note);
    }
    return out;
  }

  /* ---------- question thread ---------- */
  function buildQuestion(thread) {
    const q = state.question;
    const prompt = el('section', 'prompt-card');
    prompt.append(el('p', 'prompt-kicker', 'You'), el('h2', 'prompt-title', q.prompt || 'How long do we cache tide readings?'));
    thread.append(prompt);

    if (q.phase === 'ready') {
      const card = el('section', 'answer-card');
      card.append(el('p', 'hint', 'No answer yet. Asking the sample question returns a fixed local answer about the cache lifetime.'));
      const ask = btn('askBtn', 'primary', 'Ask sample question', 'play');
      ask.addEventListener('click', () => startAnswer());
      card.append(ask);
      thread.append(card);
    } else {
      const card = el('section', 'answer-card');
      const head = el('div', 'msg-head');
      const avatar = ph('pulse');
      avatar.classList.add('msg-avatar');
      head.append(avatar, el('span', 'msg-who', 'SynapBench'), el('span', 'msg-role', 'Answer'));
      card.append(head);
      const answer = el('p', 'answer-text');
      answer.id = 'answerText';
      answer.textContent = q.answer;
      card.append(answer);
      if (q.phase === 'streaming') {
        const row = el('div', 'live-row');
        row.append(ph('circle-notch'), el('span', null, 'Reading src/config.js · composing the answer'));
        card.append(row);
      } else {
        const actions = el('div', 'answer-actions');
        const replay = btn('askBtn', 'secondary', 'Replay answer', 'arrow-clockwise');
        replay.addEventListener('click', () => startAnswer());
        const chip = el('span', 'chip');
        chip.append(ph('file-code'), document.createTextNode('src/config.js'));
        actions.append(replay, chip);
        card.append(actions);
      }
      thread.append(card);
    }
    const events = q.phase === 'ready'
      ? [{ text: 'Waiting for a question', icon: 'clock' }]
      : q.phase === 'streaming'
        ? [{ text: 'Read src/config.js' }, { text: 'Answer started', icon: 'circle-notch' }]
        : [{ text: 'Read src/config.js' }, { text: 'Answer started' }, { text: 'Answer complete' }];
    thread.append(buildActivity(events));
  }

  function startAnswer() {
    if (state.question.phase === 'streaming') return;
    clearInterval(streamTimer);
    state.question.phase = 'streaming';
    state.question.answer = '';
    state.question.events = ['Read src/config.js', 'Answer started'];
    render();
    announce('Answer started');
    scrollToBottom();
    const chunks = ['Tidepool caches each reading for one minute. ', 'The TTL setting in src/config.js ', 'is 60 seconds.'];
    const delay = effectiveReduced() ? 0 : 350;
    let i = 0;
    streamTimer = setInterval(() => {
      state.question.answer += chunks[i] || '';
      const node = $('answerText');
      if (node) node.textContent = state.question.answer;
      i += 1;
      if (i >= chunks.length) finishAnswer();
    }, delay);
  }

  function finishAnswer() {
    if (streamTimer) { clearInterval(streamTimer); streamTimer = null; }
    state.question.phase = 'answered';
    state.question.answer = 'Tidepool caches each reading for one minute. The TTL setting in src/config.js is 60 seconds.';
    render();
    announce('Answer complete');
    scrollToBottom();
  }

  /* ---------- coding thread ---------- */
  function buildCoding(thread) {
    const c = state.coding;
    const prompt = el('section', 'prompt-card');
    prompt.append(el('p', 'prompt-kicker', 'You'), el('h2', 'prompt-title', 'Shorten the cache lifetime to 30 seconds. Update the test and show me the patch before writing.'));
    thread.append(prompt);

    const ans = el('section', 'answer-card');
    const head = el('div', 'msg-head');
    const avatar = ph('code');
    avatar.classList.add('msg-avatar');
    head.append(avatar, el('span', 'msg-who', 'Patch author'), el('span', 'msg-role', 'Proposed patch'));
    ans.append(head);
    ans.append(el('p', 'answer-text', 'The harbor view can show readings up to a minute old. I propose halving the cache lifetime and changing the matching test.'));

    const changes = el('div', 'change-card');
    for (const [file, desc] of [['src/config.js', 'TTL 60 → 30'], ['test/cache.js', 'expect 60 → 30']]) {
      const row = el('div', 'change-row');
      row.append(ph('file-code'), el('code', null, file), el('span', 'change-desc', desc));
      changes.append(row);
    }
    ans.append(changes);

    const copy = decisionCopy();
    const decision = el('p', 'decision');
    decision.id = 'decision';
    decision.tabIndex = -1;
    decision.dataset.tone = copy.tone;
    decision.append(ph(copy.icon), el('span', null, copy.text));
    ans.append(decision);

    if (c.decision === 'pending') {
      const actions = el('div', 'answer-actions');
      const review = btn('reviewBtn', 'primary', 'Review request', 'shield-check');
      review.addEventListener('click', openDialog);
      actions.append(review);
      ans.append(actions);
    }
    thread.append(ans);
    thread.append(buildActivity([
      { text: 'Compared src/config.js with test/cache.js' },
      { text: 'Prepared two changes' },
      { text: copy.text, icon: copy.icon },
    ]));
  }

  /* ---------- goal thread ---------- */
  function buildGoal(thread) {
    const g = state.goal;
    const prompt = el('section', 'prompt-card');
    prompt.append(el('p', 'prompt-kicker', 'You'), el('h2', 'prompt-title', 'Prepare the patch and have a second agent check the new lifetime independently.'));
    thread.append(prompt);

    const ans = el('section', 'answer-card');
    const head = el('div', 'msg-head');
    const avatar = ph('tree-structure');
    avatar.classList.add('msg-avatar');
    head.append(avatar, el('span', 'msg-who', 'Coordinator'), el('span', 'msg-role', 'Goal'));
    ans.append(head);
    const report = el('p', 'answer-text');
    report.id = 'report';
    report.tabIndex = -1;
    report.textContent = g.phase === 'blocked'
      ? 'The verifier needs the patch snapshot. Inspect the prerequisite in the inspector to finish it.'
      : g.phase === 'ready'
        ? 'The patch is ready. The verifier can now check both files.'
        : 'The verifier confirmed the 30-second lifetime in both files.';
    ans.append(report);

    const mini = el('div', 'mini-chain');
    const buildChip = el('span', 'chip');
    buildChip.append(ph('code'), document.createTextNode('Patch author: ' + (g.phase === 'blocked' ? 'Preparing patch' : 'Patch ready')));
    const verifyChip = el('span', 'chip');
    verifyChip.append(ph('shield-check'), document.createTextNode('Verifier: ' + (g.phase === 'blocked' ? 'Blocked by patch author' : g.phase === 'ready' ? 'Ready to verify' : 'Passed')));
    mini.append(buildChip, ph('arrow-right', 'mini-arrow'), verifyChip);
    ans.append(mini);
    thread.append(ans);
    thread.append(buildActivity([
      { text: 'Assigned patch author and verifier' },
      { text: g.phase === 'blocked' ? 'Preparing patch' : 'Patch ready', icon: g.phase === 'blocked' ? 'clock' : 'check' },
      { text: g.phase === 'blocked' ? 'Blocked by patch author' : g.phase === 'ready' ? 'Ready to verify' : 'Passed', icon: g.phase === 'complete' ? 'check-circle' : 'clock' },
    ]));
  }

  /* ---------- inspector ---------- */
  function inspHead(title, chipText) {
    const head = el('div', 'insp-head');
    head.append(el('h2', null, title));
    if (chipText) head.append(el('span', 'chip', chipText));
    return head;
  }

  function buildQuestionInspector(insp) {
    insp.append(inspHead('Inspector', 'Source'));
    const source = el('section', 'panel-card');
    const title = el('div', 'card-title');
    title.append(ph('file-code'), el('span', null, 'src/config.js'));
    source.append(title);
    const pre = el('pre', 'code-block');
    pre.append(el('code', null, 'export const TTL = 60;'));
    source.append(pre);
    source.append(el('p', 'hint', 'Time to live, in seconds. The question uses this original snapshot.'));
    insp.append(source);

    const ctx = el('section', 'panel-card');
    ctx.append(el('h3', null, 'Context'));
    const dl = el('dl', 'meta-list');
    for (const [k, v] of [['Project', 'Tidepool'], ['Branch', 'main'], ['Mode', 'Local fixture']]) {
      const row = el('div');
      row.append(el('dt', null, k), el('dd', null, v));
      dl.append(row);
    }
    ctx.append(dl);
    insp.append(ctx);
  }

  function diffLines(file) {
    return file === 'config'
      ? [{ n: 7, sign: '-', type: 'del', text: 'export const TTL = 60;' }, { n: 7, sign: '+', type: 'add', text: 'export const TTL = 30;' }]
      : [{ n: 12, sign: '-', type: 'del', text: 'expect(TTL).toBe(60);' }, { n: 12, sign: '+', type: 'add', text: 'expect(TTL).toBe(30);' }];
  }

  function buildCodingInspector(insp) {
    const c = state.coding;
    insp.append(inspHead('Inspector', 'Changes +2 −2'));
    const tabs = el('div', 'file-tabs');
    for (const [id, file, label] of [['file-config', 'config', 'src/config.js'], ['file-test', 'test', 'test/cache.js']]) {
      const tab = el('button', 'file-tab');
      tab.type = 'button';
      tab.id = id;
      tab.setAttribute('aria-pressed', String(c.file === file));
      tab.append(ph('file-code'), el('span', null, label));
      tab.addEventListener('click', () => {
        state.coding.file = file;
        render('file-' + file);
      });
      tabs.append(tab);
    }
    insp.append(tabs);

    const diff = el('div', 'diff-card');
    diff.id = 'diff';
    diff.setAttribute('role', 'group');
    diff.setAttribute('aria-label', c.file === 'config' ? 'Diff of src/config.js' : 'Diff of test/cache.js');
    for (const line of diffLines(c.file)) {
      const row = el('div', 'diff-row ' + line.type);
      row.append(el('span', 'diff-ln', String(line.n)), el('span', 'diff-sign', line.sign), el('code', 'diff-code', line.text));
      diff.append(row);
    }
    insp.append(diff);

    const scope = el('p', 'scope');
    scope.id = 'scope';
    scope.textContent = c.decision === 'pending'
      ? 'Proposed patch only. Review both files before deciding.'
      : c.decision === 'denied' ? 'Rejected patch' : 'Simulated patch applied';
    insp.append(scope);

    const meta = el('section', 'panel-card');
    const title = el('div', 'card-title');
    title.append(ph('info'), el('span', null, 'Review notes'));
    meta.append(title);
    meta.append(el('p', 'hint', c.decision === 'pending'
      ? 'Reading or dismissing the request leaves it pending. Deny and approve are separate runs.'
      : 'Reset the scenario to run the other decision.'));
    insp.append(meta);
  }

  function buildGoalInspector(insp) {
    const g = state.goal;
    insp.append(inspHead('Inspector', 'Agents'));
    const chain = el('ol', 'chain');

    const buildState = g.phase === 'blocked' ? 'Preparing patch' : 'Patch ready';
    const verifyState = g.phase === 'blocked' ? 'Blocked by patch author' : g.phase === 'ready' ? 'Ready to verify' : 'Passed';

    const author = el('li', 'agent-card');
    const authorHead = el('div', 'agent-head');
    authorHead.append(ph('code', 'agent-icon'));
    const authorText = el('div');
    authorText.append(el('p', 'agent-title', 'Patch author'), el('p', 'agent-role', 'Prepares the patch'));
    authorHead.append(authorText);
    const authorStatus = el('span', 'agent-status');
    authorStatus.id = 'builderState';
    authorStatus.dataset.tone = g.phase === 'blocked' ? 'warn' : 'ok';
    authorStatus.append(ph(g.phase === 'blocked' ? 'clock' : 'check-circle'), el('span', null, buildState));
    authorHead.append(authorStatus);
    author.append(authorHead);
    author.append(el('p', 'agent-copy', 'Prepare config and test changes in an isolated snapshot. No project writes.'));

    const inspect = btn('inspectPrereq', 'secondary', g.inspecting ? 'Hide prerequisite' : 'Inspect prerequisite', 'link-simple');
    inspect.setAttribute('aria-expanded', String(g.inspecting));
    inspect.setAttribute('aria-controls', 'prereq');
    inspect.addEventListener('click', () => {
      state.goal.inspecting = !state.goal.inspecting;
      render('inspectPrereq');
    });
    author.append(inspect);
    if (g.inspecting) {
      const prereq = el('div', 'prereq');
      prereq.id = 'prereq';
      prereq.append(el('p', null, 'Prepare config and test changes in an isolated snapshot. No project writes.'));
      if (g.phase === 'blocked') {
        const finish = btn('finishPatch', 'primary', 'Finish patch', 'check');
        finish.addEventListener('click', finishPatch);
        prereq.append(finish);
      } else {
        prereq.append(el('p', 'hint', g.phase === 'ready' ? 'Patch snapshot ready. The verifier can now run.' : 'Patch snapshot verified.'));
      }
      author.append(prereq);
    }
    chain.append(author);

    const edge = el('li', 'chain-edge');
    edge.setAttribute('aria-hidden', 'true');
    edge.append(ph('arrow-right'), el('span', null, 'blocks'));
    chain.append(edge);

    const verifier = el('li', 'agent-card');
    const verifyHead = el('div', 'agent-head');
    verifyHead.append(ph('shield-check', 'agent-icon'));
    const verifyText = el('div');
    verifyText.append(el('p', 'agent-title', 'Verifier'), el('p', 'agent-role', 'Verifies the patch'));
    verifyHead.append(verifyText);
    const verifyStatus = el('span', 'agent-status');
    verifyStatus.id = 'verifierState';
    verifyStatus.dataset.tone = g.phase === 'blocked' ? 'warn' : g.phase === 'ready' ? 'info' : 'ok';
    verifyStatus.append(ph(g.phase === 'blocked' ? 'warning' : g.phase === 'ready' ? 'arrow-right' : 'check-circle'), el('span', null, verifyState));
    verifyHead.append(verifyStatus);
    verifier.append(verifyHead);

    const verify = btn('verifyBtn', 'primary', 'Run verification', 'shield-check');
    verify.disabled = g.phase !== 'ready';
    verify.addEventListener('click', runVerify);
    verifier.append(verify);
    if (g.phase === 'blocked') verifier.append(el('p', 'hint', 'Finish the patch author\'s prerequisite before verification.'));
    if (g.phase === 'complete') verifier.append(el('p', 'hint', 'Verified both files in the simulation.'));
    chain.append(verifier);
    insp.append(chain);
  }

  /* ---------- goal actions ---------- */
  function finishPatch() {
    if (state.goal.phase !== 'blocked' || !state.goal.inspecting) return;
    state.goal.phase = 'ready';
    render('verifyBtn');
    announce('Patch ready. Verifier can now run.');
  }
  function runVerify() {
    if (state.goal.phase !== 'ready') return;
    state.goal.phase = 'complete';
    render('report');
    announce('Goal complete. Verifier passed.');
  }

  /* ---------- dialog ---------- */
  function openDialog() {
    if (state.coding.decision !== 'pending' || dialog.open) return;
    dialog.showModal();
  }
  function decide(decision) {
    if (!dialog.open || state.coding.decision !== 'pending') return;
    state.coding.decision = decision;
    dialog.close();
    render('decision');
    announce(decisionCopy().text);
  }
  $('dialogDismiss').addEventListener('click', () => dialog.close());
  $('dialogDeny').addEventListener('click', () => decide('denied'));
  $('dialogApprove').addEventListener('click', () => decide('approved'));
  dialog.addEventListener('close', () => {
    if (state.coding.decision === 'pending') announce('Request remains pending.');
  });

  /* ---------- render ---------- */
  function scrollToBottom() {
    const scroller = $('convScroll');
    scroller.scrollTop = scroller.scrollHeight;
  }

  function render(focusId) {
    const status = statusFor(state.task);
    for (const task of TASKS) {
      const nav = $('nav-' + task);
      if (task === state.task) nav.setAttribute('aria-current', 'true'); else nav.removeAttribute('aria-current');
      $('nav-status-' + task).textContent = statusFor(task).text;
    }
    $('convKicker').textContent = SCENARIOS[state.task].kicker;
    $('sceneTitle').textContent = SCENARIOS[state.task].title;
    const pill = $('statusPill');
    pill.dataset.tone = status.tone;
    pill.replaceChildren(ph(status.icon), el('span', null, status.text));

    const thread = $('thread');
    thread.replaceChildren();
    if (state.task === 'question') buildQuestion(thread);
    else if (state.task === 'coding') buildCoding(thread);
    else buildGoal(thread);
    if (state.task !== 'question') thread.append(...extrasFor(state.task));

    const insp = $('inspectorInner');
    insp.replaceChildren();
    if (state.task === 'question') buildQuestionInspector(insp);
    else if (state.task === 'coding') buildCodingInspector(insp);
    else buildGoalInspector(insp);

    $('prompt').placeholder = state.task === 'question'
      ? 'Ask about the cache or project… (fixture only)'
      : 'Follow-up (fixture note only)';

    applyLayout();
    if (focusId) {
      const target = $(focusId);
      if (target) target.focus();
    }
  }

  function canViewTransition() {
    return typeof document.startViewTransition === 'function'
      && html.dataset.motion === 'expressive'
      && html.dataset.reduced !== 'true';
  }

  function switchTask(task) {
    if (!TASKS.includes(task) || task === state.task) return;
    const swap = () => {
      state.task = task;
      render();
      scrollToBottom();
      announce(SCENARIOS[task].kicker + ' · ' + statusFor(task).text);
    };
    if (canViewTransition()) {
      try { document.startViewTransition(swap); return; } catch { /* fall through */ }
    }
    swap();
  }

  /* ---------- wiring ---------- */
  for (const b of document.querySelectorAll('.scenario-btn')) {
    b.addEventListener('click', () => switchTask(b.dataset.task));
  }

  $('resetScenario').addEventListener('click', () => {
    const task = state.task;
    if (task === 'question') {
      clearInterval(streamTimer);
      streamTimer = null;
      state.question = { phase: 'ready', prompt: '', answer: '', events: [] };
    } else if (task === 'coding') {
      state.coding = { decision: 'pending', file: 'config', extras: [] };
    } else {
      state.goal = { phase: 'blocked', inspecting: false, extras: [] };
    }
    render();
    scrollToBottom();
    announce('Scenario reset. ' + statusFor(task).text);
  });

  $('composer').addEventListener('submit', e => {
    e.preventDefault();
    const input = $('prompt');
    const value = input.value.trim();
    if (!value) { input.focus(); return; }
    input.value = '';
    if (state.task === 'question') {
      if (state.question.phase === 'streaming') return;
      state.question.prompt = value;
      state.question.answer = '';
      state.question.events = [];
      startAnswer();
    } else {
      state[state.task].extras.push(value);
      render();
      scrollToBottom();
      announce('Follow-up noted. This local fixture does not call a model.');
    }
  });

  for (const b of document.querySelectorAll('.pal-btn')) {
    b.addEventListener('click', () => {
      state.theme.family = b.dataset.family;
      applyTheme();
      announce((b.title || b.dataset.family).replace(' palette', '') + ' palette');
    });
  }
  for (const b of document.querySelectorAll('[data-appearance]')) {
    b.addEventListener('click', () => {
      state.theme.appearance = b.dataset.appearance;
      applyTheme();
      announce('Appearance: ' + b.dataset.appearance);
    });
  }
  for (const b of document.querySelectorAll('[data-motion]')) {
    b.addEventListener('click', () => {
      state.theme.motion = b.dataset.motion;
      applyTheme();
      announce('Motion: ' + b.dataset.motion);
    });
  }
  $('reduceToggle').addEventListener('change', e => {
    state.theme.reduce = e.target.checked;
    applyTheme();
    announce(e.target.checked ? 'Reduced motion simulated' : 'Reduced motion simulation off');
  });
  $('appearanceToggle').addEventListener('click', () => {
    state.theme.appearance = resolvedAppearance() === 'light' ? 'dark' : 'light';
    applyTheme();
    announce('Appearance: ' + state.theme.appearance);
  });
  lightQuery.addEventListener('change', () => { if (state.theme.appearance === 'system') applyTheme(); });
  reducedQuery.addEventListener('change', () => applyTheme());

  for (const handle of document.querySelectorAll('.resizer')) initResizer(handle);
  $('toggleLeft').addEventListener('click', () => togglePanel('left'));
  $('toggleRight').addEventListener('click', () => togglePanel('right'));
  $('scrim').addEventListener('click', () => {
    state.layout.left = false;
    state.layout.right = false;
    applyLayout();
  });
  document.addEventListener('click', e => {
    const menu = $('appearanceMenu');
    if (menu.open && !menu.contains(e.target)) menu.open = false;
  });
  document.addEventListener('keydown', e => {
    if (e.ctrlKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 'b') {
      e.preventDefault();
      togglePanel('left');
      return;
    }
    if (e.key !== 'Escape') return;
    const menu = $('appearanceMenu');
    if (menu.open) { menu.open = false; menu.querySelector('summary').focus(); return; }
    if (!dialog.open && narrowQuery.matches && (state.layout.left || state.layout.right)) {
      state.layout.left = false;
      state.layout.right = false;
      applyLayout();
      announce('Panels closed');
    }
  });

  narrowQuery.addEventListener('change', e => {
    state.layout.left = !e.matches;
    state.layout.right = !e.matches;
    applyLayout();
  });

  if (narrowQuery.matches) {
    state.layout.left = false;
    state.layout.right = false;
  }
  applyTheme();
  render();
  scrollToBottom();
})();
