// Local, independent snapshots: no persistence, command transport or provider.
const byId = id => document.getElementById(id);
const layouts = ['focus', 'workbench', 'control'];
const tasks = ['question', 'coding', 'goal'];
// Local files can replace a fragment but not their query string.
const query = new URLSearchParams(location.protocol === 'file:' && location.hash
  ? location.hash.slice(1) : location.search);
let layout = layouts.includes(query.get('variant')) ? query.get('variant') : 'workbench';
let task = tasks.includes(query.get('task')) ? query.get('task') : 'coding';
const initial = {question: 'Ready', coding: 'Pending approval', goal: 'Blocked'};
const state = {...initial};
let file = 'configFile';
let expanded = false;
let inspecting = false;
let timer;
const modal = document.querySelector('dialog');
const notice = text => document.querySelector('[role=status]').textContent = text;
const pressed = (id, value) => byId(id).setAttribute('aria-pressed', value);
const show = (id, visible) => byId(id).hidden = !visible;
const text = (id, value) => byId(id).textContent = value;

function render() {
  if (document.body.dataset.layout !== layout) {
    document.body.dataset.layout = layout;
    // Keep visual and keyboard order identical, including the stacked view.
    document.querySelector(layout === 'control' ? 'nav' : 'article').after(byId('inspector'));
  }
  for (const id of layouts) pressed(id, layout === id);
  for (const id of tasks) pressed(id, task === id);
  for (const section of document.querySelectorAll('[data-task]')) section.hidden = section.dataset.task !== task;
  const pending = state.coding === initial.coding;
  const blocked = state.goal === initial.goal;
  const complete = state.goal === 'Goal complete';
  text('state', state[task]);
  show('inspect', layout === 'focus');
  show('inspector', layout !== 'focus' || expanded);
  byId('inspect').setAttribute('aria-expanded', expanded);
  text('inspect', `${expanded ? 'Hide' : 'Show'} ${{coding:'diffs',goal:'agents',question:'source'}[task]}`);
  show('review', task === 'coding' && pending);
  text('decision', pending ? 'Waiting for your decision. No edits yet.' : state.coding === 'Denied' ? 'Request denied. Both files are unchanged.' : 'Approved once. Both changes applied in the simulation.');
  text('scope', pending ? 'Proposed patch only. Review both files before deciding.' : state.coding === 'Denied' ? 'Rejected patch' : 'Simulated patch applied');
  const config = file === 'configFile';
  pressed('configFile', config);
  pressed('testFile', !config);
  byId('diff').replaceChildren(...[60,30].map((value, i) => {
    const line = document.createElement('pre');
    line.textContent = (i ? '+ ' : '- ') + (config ? `export const TTL = ${value};` : `expect(TTL).toBe(${value});`);
    return line;
  }));
  text('buildState', blocked ? 'Preparing patch' : 'Patch ready');
  text('verifyState', blocked ? 'Blocked by patch author' : complete ? 'Passed' : 'Ready to verify');
  text('report', blocked ? 'The verifier needs the patch snapshot. Inspect the prerequisite to finish it.' : complete ? 'The verifier confirmed the 30-second lifetime in both files.' : 'The patch is ready. The verifier can now check both files.');
  byId('verify').disabled = blocked || complete;
  byId('builder').setAttribute('aria-expanded', inspecting);
  show('prerequisite', inspecting);
  show('finish', blocked);
  byId('ask').disabled = state.question === 'Streaming';
  text('ask', state.question === 'Answered' ? 'Replay answer' : 'Ask sample question');
  const events = {
    question: state.question === 'Ready' ? ['Waiting for a question'] : ['Read src/config.js', state.question],
    coding: ['Compared src/config.js with test/cache.js', 'Prepared two changes', state.coding],
    goal: ['Assigned patch author and verifier', byId('buildState').textContent, byId('verifyState').textContent]
  }[task];
  text('activity', `Activity (${events.length})`);
  byId('events').replaceChildren(...events.map(value => Object.assign(document.createElement('li'), {textContent:value})));
}

function navigate() {
  const prefix = location.protocol === 'file:' ? '#' : '?';
  history.replaceState(null, '', `${prefix}variant=${layout}&task=${task}`);
  render();
}
for (const id of layouts) byId(id).onclick = () => {
  layout = id;
  navigate();
};
for (const id of tasks) byId(id).onclick = () => {
  task = id;
  expanded = false;
  document.querySelector('details').open = false;
  navigate();
  notice(state[task]);
};
byId('theme').onchange = e => document.documentElement.dataset.theme = e.target.value;
byId('inspect').onclick = () => { expanded = !expanded; render(); };
for (const id of ['configFile','testFile']) byId(id).onclick = () => { file = id; render(); };
byId('review').onclick = () => { if (task === 'coding' && state.coding === initial.coding) modal.showModal(); };
byId('close').onclick = () => modal.close();
for (const id of ['approve','deny']) byId(id).onclick = () => {
  if (!modal.open || state.coding !== initial.coding) return;
  modal.close();
  state.coding = id === 'approve' ? 'Edit simulated' : 'Denied';
  render();
  byId('activity').focus();
  notice(byId('decision').textContent);
};
byId('builder').onclick = () => { inspecting = !inspecting; render(); };
byId('finish').onclick = () => {
  if (!inspecting || state.goal !== 'Blocked') return;
  state.goal = 'Ready to verify';
  render();
  byId('verify').focus();
  notice(state.goal);
};
byId('verify').onclick = () => {
  if (state.goal !== 'Ready to verify') return;
  state.goal = 'Goal complete';
  render();
  byId('builder').focus();
  notice(state.goal);
};
byId('ask').onclick = () => {
  const chunks = ['Tidepool caches each reading for one minute. ', 'The TTL setting in src/config.js ', 'is 60 seconds.'];
  state.question = 'Streaming';
  text('answer', '');
  byId('activity').focus();
  render();
  notice('Answer started');
  timer = setInterval(() => {
    byId('answer').append(chunks.shift());
    if (!chunks.length) {
      clearInterval(timer);
      state.question = 'Answered';
      if (task === 'question') { render(); notice('Answer complete'); }
    }
  }, matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 350);
};
byId('reset').onclick = () => {
  if (task === 'question') { clearInterval(timer); text('answer', ''); }
  if (task === 'coding') file = 'configFile';
  if (task === 'goal') inspecting = false;
  state[task] = initial[task];
  document.querySelector('details').open = false;
  render();
  notice(`Scenario reset. ${state[task]}`);
};
render();
