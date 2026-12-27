/*
 * ImpKeeper desktop/web parity smoke driver (schema impkeeper.desktop-smoke.v1).
 *
 * The same driver runs inside the Tauri 2 / WebKitGTK desktop wrapper (injected
 * as a webview initialization script and answering through the local
 * `desktop_smoke_report` command) and inside headless Chromium (injected with
 * Playwright `addInitScript` and answering through `window.__impkeeperSmokeTransport`).
 *
 * It exercises the built, read-only fixture shell only: no live provider, no
 * network, no writes to task state, approvals or configuration. Results are
 * labelled local fixture/build evidence.
 */
(function () {
  'use strict';

  var HIDDEN_MARKER = 'hidden-reasoning-marker-must-not-render';
  var AXE_TAGS = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'];
  var FAMILIES = ['relay', 'ion', 'pulsar', 'phosphor'];
  var APPEARANCES = ['dark', 'light'];
  var EXPECTED_CSP =
    "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'";

  var state = {
    errors: [],
    consoleErrors: [],
    requests: [],
  };

  try {
    window.localStorage.clear();
  } catch (error) {
    state.errors.push('localStorage.clear: ' + String(error));
  }

  window.addEventListener('error', function (event) {
    state.errors.push(String((event && event.message) || (event && event.error) || 'error'));
  });
  window.addEventListener('unhandledrejection', function (event) {
    state.errors.push('unhandledrejection: ' + String(event && event.reason));
  });

  var originalConsoleError = console.error;
  console.error = function () {
    state.consoleErrors.push(
      Array.prototype.map
        .call(arguments, function (value) {
          return String(value);
        })
        .join(' '),
    );
    return originalConsoleError.apply(console, arguments);
  };
  if (typeof window.fetch === 'function') {
    var originalFetch = window.fetch;
    window.fetch = function (input) {
      state.requests.push('fetch:' + resolveUrl((input && input.url) || input));
      return originalFetch.apply(this, arguments);
    };
  }
  if (typeof window.XMLHttpRequest === 'function') {
    var originalOpen = window.XMLHttpRequest.prototype.open;
    window.XMLHttpRequest.prototype.open = function (method, url) {
      state.requests.push('xhr:' + resolveUrl(url));
      return originalOpen.apply(this, arguments);
    };
  }
  if (typeof navigator.sendBeacon === 'function') {
    var originalBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = function (url) {
      state.requests.push('beacon:' + resolveUrl(url));
      return originalBeacon.apply(null, arguments);
    };
  }
  if (typeof window.EventSource === 'function') {
    var OriginalEventSource = window.EventSource;
    window.EventSource = function (url) {
      state.requests.push('eventsource:' + resolveUrl(url));
      return new OriginalEventSource(url, arguments[1]);
    };
    window.EventSource.prototype = OriginalEventSource.prototype;
  }
  if (typeof window.WebSocket === 'function') {
    var OriginalWebSocket = window.WebSocket;
    window.WebSocket = function (url) {
      state.requests.push('websocket:' + resolveUrl(url));
      return new OriginalWebSocket(url, arguments[1]);
    };
    window.WebSocket.prototype = OriginalWebSocket.prototype;
  }

  function sleep(ms) {
    return new Promise(function (resolve) {
      setTimeout(resolve, ms);
    });
  }

  function nextFrame() {
    return new Promise(function (resolve) {
      requestAnimationFrame(function () {
        resolve();
      });
    });
  }

  function byTestId(id) {
    return document.querySelector('[data-testid="' + id + '"]');
  }

  /** Rendered-text independent of CSS text-transform differences between engines. */
  function contentOf(element) {
    if (!element) {
      return '';
    }
    return String(element.textContent || '');
  }

  function resolveUrl(url) {
    try {
      return new URL(String(url), window.location.href).href;
    } catch {
      return String(url);
    }
  }

  /**
   * Local-only URL allowlist: the embedded page origin (Tauri custom protocol
   * or the loopback preview server), local Tauri IPC and inline data/blob URLs.
   */
  function isLocalUrl(url) {
    var value = String(url || '');
    if (value.indexOf('ipc://localhost/') === 0) {
      return true;
    }
    if (value.indexOf('data:') === 0 || value.indexOf('blob:') === 0) {
      return true;
    }
    var origin = window.location && window.location.origin;
    return !!origin && (value === origin || value.indexOf(origin + '/') === 0);
  }

  function allBySelector(selector) {
    return Array.prototype.slice.call(document.querySelectorAll(selector));
  }

  function textOf(element) {
    if (!element) {
      return '';
    }
    return String(element.innerText || element.textContent || '');
  }

  function isVisible(element) {
    if (!element || element.hidden) {
      return false;
    }
    var rects = element.getClientRects();
    return rects.length > 0 && rects[0].width > 0 && rects[0].height > 0;
  }

  // Preferences live in the modal Settings window; it is opened per use.
  async function openSettings(tab) {
    if (!byTestId('settings-dialog')) {
      byTestId('open-settings').click();
      await nextFrame();
    }
    byTestId('settings-tab-' + tab).click();
    await nextFrame();
  }

  async function closeSettings() {
    byTestId('settings-close').click();
    await nextFrame();
  }

  async function clickSetting(testId) {
    var motion = testId.indexOf('motion-') === 0 || testId === 'reduce-motion-sim';
    await openSettings(motion ? 'motion' : 'appearance');
    byTestId(testId).click();
    await nextFrame();
    await closeSettings();
  }

  async function waitFor(predicate, timeoutMs, label) {
    var deadline = Date.now() + (timeoutMs || 5000);
    while (Date.now() < deadline) {
      var value = predicate();
      if (value) {
        return value;
      }
      await sleep(20);
    }
    throw new Error('wait_timeout: ' + (label || 'condition'));
  }

  function fireKey(target, key, init) {
    var event = new KeyboardEvent(
      'keydown',
      Object.assign({ key: key, bubbles: true, cancelable: true }, init || {}),
    );
    target.dispatchEvent(event);
    return event;
  }

  var checks = [];
  function check(id, ok, detail) {
    checks.push(
      ok
        ? { id: id, ok: true }
        : { id: id, ok: false, detail: detail === undefined ? 'failed' : String(detail) },
    );
    return !!ok;
  }

  var OFFICE_VIEW_ONLY_CONTROLS = {
    motion: { testId: 'office-motion-toggle', labels: ['Pause motion', 'Resume motion'] },
    'jump-live': { testId: 'office-jump-live', labels: ['Jump to live'] },
  };

  var SCENARIO_SIM_CONTROLS = {
    'review-approve': { testId: 'review-approve', labels: ['Approve once'] },
    'review-deny': { testId: 'review-deny', labels: ['Deny'] },
    'ask-sample-question': {
      testId: 'ask-sample-question',
      labels: ['Ask sample question', 'Replay answer'],
    },
  };

  function accessibleName(element) {
    function normalise(value) {
      return (value || '').replace(/\s+/g, ' ').trim();
    }
    var labelledBy = element.getAttribute('aria-labelledby');
    if (labelledBy && normalise(labelledBy).length > 0) {
      var text = normalise(
        labelledBy
          .split(/\s+/)
          .map(function (id) {
            var node = document.getElementById(id);
            return node ? node.textContent || '' : '';
          })
          .join(' '),
      );
      if (text.length > 0) {
        return text;
      }
    }
    var ariaLabel = normalise(element.getAttribute('aria-label'));
    if (ariaLabel.length > 0) {
      return ariaLabel;
    }
    var content = normalise(
      element.tagName === 'INPUT' ? element.getAttribute('value') : element.textContent,
    );
    if (content.length > 0) {
      return content;
    }
    return normalise(element.getAttribute('title'));
  }

  function countNoAuthorityButtons() {
    var pattern =
      /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;
    return allBySelector(
      'button, [role="button"], input[type="button"], input[type="submit"], input[type="reset"]',
    ).filter(function (button) {
      var label = accessibleName(button);
      if (!pattern.test(label)) {
        return false;
      }
      var control = button.getAttribute('data-office-control');
      if (control && Object.prototype.hasOwnProperty.call(OFFICE_VIEW_ONLY_CONTROLS, control)) {
        var allowed = OFFICE_VIEW_ONLY_CONTROLS[control];
        if (
          button.getAttribute('data-testid') === allowed.testId &&
          allowed.labels.indexOf(label) >= 0
        ) {
          return false;
        }
      }
      if (button.getAttribute('data-simulation-control') === 'true') {
        var simId = button.getAttribute('data-testid');
        if (simId && Object.prototype.hasOwnProperty.call(SCENARIO_SIM_CONTROLS, simId)) {
          var simAllowed = SCENARIO_SIM_CONTROLS[simId];
          if (simAllowed.testId === simId && simAllowed.labels.indexOf(label) >= 0) {
            return false;
          }
        }
      }
      return true;
    }).length;
  }

  async function measure(fn) {
    var start = performance.now();
    fn();
    await nextFrame();
    await nextFrame();
    return Math.round((performance.now() - start) * 10) / 10;
  }

  async function signalReady(payload) {
    if (typeof window.__impkeeperSmokeReady === 'function') {
      window.__impkeeperSmokeReady(payload);
      return;
    }
    if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === 'function') {
      try {
        await window.__TAURI_INTERNALS__.invoke('desktop_smoke_ready', {
          ready: JSON.stringify(payload),
        });
      } catch (error) {
        state.errors.push('desktop_smoke_ready: ' + String(error));
      }
    }
  }

  async function runAxe(label) {
    if (!window.axe || typeof window.axe.run !== 'function') {
      return {
        label: label,
        error: 'axe_missing',
        violations: [],
        incomplete: 0,
        incompleteDetails: [],
      };
    }
    var results = await window.axe.run(document, {
      runOnly: { type: 'tag', values: AXE_TAGS },
    });
    return {
      label: label,
      violations: results.violations.map(function (violation) {
        return {
          id: violation.id,
          impact: violation.impact || null,
          targets: violation.nodes.slice(0, 4).map(function (node) {
            return node.target;
          }),
          messages: violation.nodes.slice(0, 4).map(function (node) {
            return String(node.failureSummary || '')
              .replace(/\s+/g, ' ')
              .slice(0, 300);
          }),
        };
      }),
      incomplete: results.incomplete.length,
      incompleteDetails: results.incomplete.slice(0, 5).map(function (item) {
        return {
          id: item.id,
          targets: item.nodes.slice(0, 3).map(function (node) {
            return node.target;
          }),
        };
      }),
    };
  }

  function rectOf(element) {
    if (!element) {
      return null;
    }
    var rect = element.getBoundingClientRect();
    return { x: rect.x, y: rect.y, width: rect.width, height: rect.height };
  }

  async function run() {
    var report = {
      schema: 'impkeeper.desktop-smoke.v1',
      host: window.__IMPKEEPER_SMOKE_HOST__ || (window.__TAURI_INTERNALS__ ? 'tauri' : 'browser'),
      userAgent: navigator.userAgent,
      viewport: { width: window.innerWidth, height: window.innerHeight },
      boot: {},
      checks: checks,
      axe: { themes: [], resync: null, totalViolations: 0 },
      privacy: {},
      timings: {},
      errors: state,
      fatal: null,
    };
    var root = null;
    var externalRequestCount = null;
    try {
      await waitFor(
        function () {
          return byTestId('shell-root');
        },
        20000,
        'shell-root',
      );
      root = byTestId('shell-root');
      report.boot.shellRootMs = Math.round(performance.now() * 10) / 10;
      if (document.readyState !== 'complete') {
        await waitFor(
          function () {
            return document.readyState === 'complete';
          },
          10000,
          'document-ready',
        );
      }
      if (document.fonts && document.fonts.ready) {
        await Promise.race([
          document.fonts.ready,
          sleep(4000).then(function () {
            return null;
          }),
        ]);
      }
      await nextFrame();
      await nextFrame();
      report.boot.readyMs = Math.round(performance.now() * 10) / 10;
      await signalReady({
        shellRootMs: report.boot.shellRootMs,
        readyMs: report.boot.readyMs,
      });

      // --- Question scenario (initial state) ---
      check(
        'question.initialScenario',
        byTestId('scenario-question') &&
          byTestId('scenario-question').getAttribute('aria-current') === 'true',
      );
      check(
        'question.simulationLabel',
        textOf(byTestId('simulation-tag')).indexOf('Local simulation') >= 0,
      );
      check(
        'question.readonlyNote',
        textOf(byTestId('readonly-note')).indexOf('no model call') >= 0,
      );
      var cspMeta = document.querySelector('meta[http-equiv="Content-Security-Policy"]');
      check(
        'question.cspMeta',
        !!cspMeta && (cspMeta.getAttribute('content') || '').trim() === EXPECTED_CSP,
        cspMeta ? cspMeta.getAttribute('content') : 'missing',
      );
      check('question.noAuthorityButtons', countNoAuthorityButtons() === 0);
      var questionThread = byTestId('thread');
      check(
        'question.thread',
        contentOf(questionThread).indexOf('Fixture answer') >= 0 &&
          contentOf(questionThread).indexOf('60-second cache lifetime') >= 0,
        JSON.stringify({
          found: !!questionThread,
          text: contentOf(questionThread).slice(0, 240),
        }),
      );
      var groups = allBySelector('section[aria-label="Grouped activity"]');
      check('question.groupedActivityRegion', groups.length === 1, 'regions=' + groups.length);
      var announcement = byTestId('activity-announcement');
      check(
        'question.activityAnnouncement',
        !!announcement &&
          announcement.getAttribute('aria-live') === 'polite' &&
          textOf(announcement).indexOf('Activity updated') >= 0,
      );
      check(
        'question.activeProject',
        textOf(byTestId('project-nav')).indexOf('Tidepool') >= 0 &&
          textOf(byTestId('status-bar')).indexOf('Tidepool') >= 0,
      );
      // The unlock notice hides on its own, so it is checked right after boot.
      var toast = byTestId('achievement-toast');
      check(
        'achievements.toastNonBlocking',
        !!toast &&
          toast.getAttribute('role') === 'status' &&
          toast.getAttribute('aria-live') === 'polite' &&
          toast.getAttribute('aria-modal') !== 'true' &&
          textOf(toast).indexOf('Achievement unlocked') >= 0 &&
          textOf(toast).indexOf('Team Lead') >= 0 &&
          textOf(toast).indexOf('Time Traveller') >= 0 &&
          textOf(toast).indexOf('First Light') < 0 &&
          (!document.activeElement || !toast.contains(document.activeElement)),
      );
      var expectedPaletteLabels = {
        relay: 'Use Relay palette',
        ion: 'Use Ion palette',
        pulsar: 'Use Pulsar palette',
        phosphor: 'Use Phosphor palette',
      };
      await openSettings('appearance');
      var paletteLabelMismatches = FAMILIES.filter(function (family) {
        var button = byTestId('family-' + family);
        return !button || button.getAttribute('aria-label') !== expectedPaletteLabels[family];
      });
      check(
        'question.paletteAccessibleNames',
        paletteLabelMismatches.length === 0,
        JSON.stringify(paletteLabelMismatches),
      );
      await closeSettings();

      // --- Coding scenario ---
      report.timings.scenarioSwitchMs = await measure(function () {
        byTestId('scenario-coding').click();
      });
      check('coding.selected', byTestId('scenario-coding').getAttribute('aria-current') === 'true');
      var pending = byTestId('pending-approval');
      check(
        'coding.pendingApproval',
        !!pending &&
          textOf(pending).indexOf('Pending approval') >= 0 &&
          textOf(pending).indexOf('Reading a request never approves it.') >= 0 &&
          textOf(pending).indexOf('approval-fixture-1') >= 0,
      );
      var changed = byTestId('changed-files');
      check(
        'coding.changedFiles',
        !!changed &&
          textOf(changed).indexOf('src/config.js') >= 0 &&
          textOf(changed).indexOf('test/cache.js') >= 0,
      );
      check(
        'coding.thread',
        contentOf(byTestId('thread')).indexOf('Fixture answer') >= 0,
        JSON.stringify({ text: contentOf(byTestId('thread')).slice(0, 240) }),
      );
      check(
        'coding.waitingPill',
        allBySelector('.sb-pill[data-status="waiting_for_approval"]').length > 0,
      );
      check('coding.noAuthorityButtons', countNoAuthorityButtons() === 0);
      var pendingBefore = textOf(pending);
      var openButton = byTestId('open-palette');
      check('coding.paletteButtonVisible', isVisible(openButton));
      openButton.click();
      var dialog = await waitFor(
        function () {
          return document.querySelector('[role="dialog"][aria-label="Command palette"]');
        },
        2000,
        'palette-dialog',
      );
      check('coding.paletteOpens', !!dialog && isVisible(dialog));
      var closeEvent = fireKey(dialog.querySelector('input[role="combobox"]') || window, 'Escape');
      check('coding.paletteEscapeCloses', closeEvent.defaultPrevented);
      await nextFrame();
      check(
        'coding.paletteClosed',
        !document.querySelector('[role="dialog"][aria-label="Command palette"]'),
      );
      check('coding.readingLeavesPending', textOf(byTestId('pending-approval')) === pendingBefore);

      // --- Goal scenario ---
      report.timings.scenarioSwitchGoalMs = await measure(function () {
        byTestId('scenario-goal').click();
      });
      var dependencies = byTestId('dependencies');
      check(
        'goal.dependencyBlocked',
        !!dependencies &&
          textOf(dependencies).indexOf('task-goal-build') >= 0 &&
          textOf(dependencies).indexOf('task-goal-verify') >= 0 &&
          textOf(dependencies).indexOf('Blocked') >= 0 &&
          allBySelector('[data-testid="dependencies"] .sb-dep-state[data-satisfied="false"]')
            .length === 1 &&
          allBySelector('[data-testid="dependencies"] .sb-dep-state').length === 1,
      );
      byTestId('task-task-goal-verify').click();
      await nextFrame();
      check(
        'goal.verifierBlocked',
        textOf(byTestId('thread')).indexOf('blocked by the recorded dependency') >= 0 &&
          !!document.querySelector('.sb-conv-head .sb-pill[data-status="blocked"]'),
      );
      byTestId('task-task-goal-build').click();
      await nextFrame();
      check(
        'goal.builderCompletedDependentStillBlocked',
        !!document.querySelector('.sb-conv-head .sb-pill[data-status="completed"]') &&
          textOf(byTestId('dependencies')).indexOf('Blocked') >= 0,
      );

      // --- Shared task views over the same fixture task graph ---
      check(
        'views.switcherPresent',
        !!byTestId('view-conversation') &&
          !!byTestId('view-list') &&
          !!byTestId('view-board') &&
          !!byTestId('view-timeline'),
      );
      byTestId('view-list').click();
      await nextFrame();
      check(
        'views.list',
        !!byTestId('task-view-list') &&
          textOf(byTestId('task-view-list')).indexOf('Independent verification') >= 0 &&
          textOf(byTestId('task-view-list')).indexOf('Prepare patch snapshot') >= 0 &&
          byTestId('view-list').getAttribute('aria-pressed') === 'true',
      );
      byTestId('view-board').click();
      await nextFrame();
      check(
        'views.board',
        !!byTestId('task-view-board') &&
          textOf(byTestId('board-col-finished')).indexOf('Prepare patch snapshot') >= 0 &&
          textOf(byTestId('board-col-blocked')).indexOf('Independent verification') >= 0 &&
          !!byTestId('board-col-unknown'),
      );
      byTestId('board-task-task-goal-verify').click();
      await nextFrame();
      check(
        'views.selectionShared',
        textOf(byTestId('task-detail')).indexOf('Independent verification') >= 0 &&
          textOf(byTestId('task-dependencies')).indexOf('task-goal-build') >= 0 &&
          byTestId('task-task-goal-verify').getAttribute('aria-current') === 'true',
      );
      byTestId('view-timeline').click();
      await nextFrame();
      check(
        'views.timeline',
        !!byTestId('task-view-timeline') &&
          textOf(byTestId('task-view-timeline')).indexOf('Latest recorded activity') >= 0 &&
          textOf(byTestId('timeline-task-task-goal-verify')).length > 0 &&
          byTestId('view-timeline').getAttribute('aria-pressed') === 'true',
      );
      check('views.noAuthorityButtons', countNoAuthorityButtons() === 0);
      byTestId('layout-preset-focus').click();
      await nextFrame();
      check(
        'views.preservedAcrossLayout',
        byTestId('view-timeline').getAttribute('aria-pressed') === 'true' &&
          !!byTestId('task-view-timeline') &&
          textOf(byTestId('task-detail')).indexOf('Independent verification') >= 0,
      );
      byTestId('layout-preset-workbench').click();
      await nextFrame();
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'views.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Shared-element morphing between views (Round 11 Q203) ---
      var morphAnimations = [];
      var originalAnimate = HTMLElement.prototype.animate;
      HTMLElement.prototype.animate = function (frames, options) {
        morphAnimations.push({ frames: frames, options: options });
        return originalAnimate.apply(this, arguments);
      };
      byTestId('view-list').click();
      await nextFrame();
      var morphAnchors = document.querySelectorAll('[data-view-morph-anchor]');
      check(
        'morph.noAnchorPlain',
        root.getAttribute('data-view-morph') === 'plain' &&
          root.getAttribute('data-view-morph-reason') === 'no-shared-element' &&
          morphAnimations.length === 0 &&
          morphAnchors.length === 1 &&
          morphAnchors[0].getAttribute('data-view-morph-anchor') === 'task-goal-verify',
      );
      byTestId('view-board').click();
      await nextFrame();
      var morphRecord = morphAnimations[0];
      check(
        'morph.appliedUnderExpressive',
        morphAnimations.length === 1 &&
          root.getAttribute('data-view-morph') === 'morph' &&
          root.getAttribute('data-view-morph-reason') === null &&
          !!morphRecord &&
          morphRecord.options.duration === 420 &&
          morphRecord.options.delay === 0 &&
          morphRecord.options.fill === 'none' &&
          morphRecord.frames.length === 2 &&
          String(morphRecord.frames[0].transform).indexOf('translate(') === 0 &&
          String(morphRecord.frames[0].transform).indexOf('scale(') > 0 &&
          morphRecord.frames[0].transformOrigin === 'left top' &&
          morphRecord.frames[1].transform === 'none' &&
          morphRecord.frames[1].transformOrigin === 'left top',
      );
      await clickSetting('motion-calm');
      byTestId('view-timeline').click();
      await nextFrame();
      check(
        'morph.calmCataloguePlain',
        root.getAttribute('data-view-morph') === 'plain' &&
          root.getAttribute('data-view-morph-reason') === 'calm-catalogue' &&
          morphAnimations.length === 1,
      );
      await clickSetting('motion-expressive');
      await clickSetting('reduce-motion-sim');
      byTestId('view-goals').click();
      await nextFrame();
      check(
        'morph.reducedMotionPlain',
        root.getAttribute('data-view-morph') === 'plain' &&
          root.getAttribute('data-view-morph-reason') === 'reduced-motion' &&
          morphAnimations.length === 1,
      );
      await clickSetting('reduce-motion-sim');
      byTestId('view-graph').click();
      await nextFrame();
      byTestId('scenario-question').click();
      await nextFrame();
      check(
        'morph.resetToIdle',
        morphAnimations.length === 2 &&
          root.getAttribute('data-view-morph') === 'idle' &&
          root.getAttribute('data-view-morph-reason') === null &&
          document.querySelectorAll('[data-morph-active="true"]').length === 0,
      );
      HTMLElement.prototype.animate = originalAnimate;
      byTestId('scenario-goal').click();
      await nextFrame();
      byTestId('view-conversation').click();
      await nextFrame();

      // --- Read-only orchestrator views: graph, agents and goals ---
      check(
        'orchestrator.switcherPresent',
        !!byTestId('view-graph') &&
          !!byTestId('view-agents') &&
          !!byTestId('view-goals') &&
          byTestId('view-graph').getAttribute('aria-pressed') === 'false' &&
          byTestId('view-agents').getAttribute('aria-pressed') === 'false' &&
          byTestId('view-goals').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-graph').click();
      await nextFrame();
      check(
        'orchestrator.graph',
        !!byTestId('task-view-graph') &&
          byTestId('view-graph').getAttribute('aria-pressed') === 'true' &&
          textOf(byTestId('graph-layer-0')).indexOf('Prepare patch snapshot') >= 0 &&
          textOf(byTestId('graph-layer-1')).indexOf('Independent verification') >= 0 &&
          textOf(byTestId('graph-edge-0')).indexOf('task-goal-build') >= 0 &&
          textOf(byTestId('graph-edge-0')).indexOf('task-goal-verify') >= 0 &&
          textOf(byTestId('graph-edge-0')).indexOf('Blocked') >= 0,
      );
      byTestId('graph-node-task-goal-verify').click();
      await nextFrame();
      check(
        'orchestrator.graphSelection',
        textOf(byTestId('task-detail')).indexOf('Independent verification') >= 0 &&
          byTestId('graph-node-task-goal-verify').getAttribute('aria-current') === 'true',
      );
      byTestId('graph-edge-from-0').click();
      await nextFrame();
      check(
        'orchestrator.edgeSelection',
        textOf(byTestId('task-detail')).indexOf('Prepare patch snapshot') >= 0 &&
          byTestId('graph-edge-from-0').getAttribute('aria-current') === 'true',
      );
      byTestId('view-agents').click();
      await nextFrame();
      check(
        'orchestrator.agents',
        !!byTestId('task-view-agents') &&
          textOf(byTestId('agent-agent-builder')).indexOf('agent-builder') >= 0 &&
          textOf(byTestId('agent-agent-builder')).indexOf('Prepare patch snapshot') >= 0 &&
          textOf(byTestId('agent-agent-verifier')).indexOf('Independent verification') >= 0 &&
          textOf(byTestId('agent-unassigned')).indexOf('No unassigned tasks.') >= 0,
      );
      byTestId('view-goals').click();
      await nextFrame();
      check(
        'orchestrator.goals',
        !!byTestId('task-view-goals') &&
          textOf(byTestId('goal-title')) === 'Verify the cache change' &&
          byTestId('goal-state').getAttribute('data-state') === 'blocked' &&
          textOf(byTestId('goal-state')).indexOf('Blocked') >= 0 &&
          textOf(byTestId('goal-counts')) === '2 tasks · 1 completed · 1 blocked' &&
          textOf(byTestId('goal-task-task-goal-verify')).indexOf('Blocked by task-goal-build') >= 0,
      );
      byTestId('goal-task-task-goal-verify').click();
      await nextFrame();
      check(
        'orchestrator.goalsSelection',
        textOf(byTestId('task-detail')).indexOf('Independent verification') >= 0 &&
          byTestId('goal-task-task-goal-verify').getAttribute('aria-current') === 'true',
      );
      check('orchestrator.noAuthorityButtons', countNoAuthorityButtons() === 0);
      byTestId('scenario-question').click();
      await nextFrame();
      byTestId('view-agents').click();
      await nextFrame();
      check(
        'orchestrator.emptyAgents',
        !!byTestId('agents-empty') &&
          textOf(byTestId('agents-empty')) === 'No recorded agent assignments.',
      );
      byTestId('scenario-goal').click();
      await nextFrame();
      byTestId('view-conversation').click();
      await nextFrame();

      // --- Read-only knowledge management view ---
      check(
        'knowledge.switcherPresent',
        !!byTestId('view-knowledge') &&
          byTestId('view-knowledge').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-knowledge').click();
      await nextFrame();
      check(
        'knowledge.viewPresent',
        !!byTestId('knowledge-view') &&
          !byTestId('thread') &&
          byTestId('view-knowledge').getAttribute('aria-pressed') === 'true',
      );
      check(
        'knowledge.indexStatus',
        textOf(byTestId('knowledge-freshness')).indexOf('Stale') >= 0 &&
          textOf(byTestId('knowledge-active-scope')).indexOf('main') >= 0 &&
          textOf(byTestId('knowledge-scopes')).indexOf('entries 14') >= 0,
      );
      check(
        'knowledge.layersAndFlags',
        textOf(byTestId('knowledge-layer-project_knowledge')).indexOf('Conflict') >= 0 &&
          textOf(byTestId('knowledge-layer-global_memory')).indexOf('Quarantined') >= 0 &&
          textOf(byTestId('knowledge-layer-agent_assignment_context')).indexOf('No entries.') >= 0,
      );
      check(
        'knowledge.preferencesReadOnly',
        textOf(byTestId('knowledge-preference-pref-cache-utc')).indexOf(
          'Prefer tide readings in UTC',
        ) >= 0 &&
          allBySelector('[data-testid="knowledge-choices-pref-cache-utc"] li')
            .map(textOf)
            .join('|') === 'Save globally|Save for this project|Ignore (default)' &&
          textOf(byTestId('knowledge-preferences')).indexOf('never approves it') >= 0,
      );
      check(
        'knowledge.exclusionsAndDeletion',
        textOf(byTestId('knowledge-exclusions')).indexOf('node_modules/') >= 0 &&
          textOf(byTestId('knowledge-deletion-kn-build-convention')).indexOf(
            'explicit owner authorization',
          ) >= 0,
      );
      check(
        'knowledge.noAuthorityButtons',
        allBySelector('[data-testid="knowledge-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'knowledge.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only vault and credential metadata management view ---
      check(
        'vault.switcherPresent',
        !!byTestId('view-vault') && byTestId('view-vault').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-vault').click();
      await nextFrame();
      check(
        'vault.viewPresent',
        !!byTestId('vault-view') &&
          !byTestId('thread') &&
          byTestId('view-vault').getAttribute('aria-pressed') === 'true',
      );
      check(
        'vault.stateAndMode',
        textOf(byTestId('vault-state-label')).indexOf('Locked') >= 0 &&
          byTestId('vault-state-label').getAttribute('data-vault-state') === 'locked' &&
          textOf(byTestId('vault-unlock-mode')) === 'Unlock mode: Manual' &&
          textOf(byTestId('vault-format')) === 'Format version: 1 · Key epoch: 1',
      );
      var vaultRowIds = allBySelector('[data-testid^="vault-credential-cred-"]').map(
        function (node) {
          return node.getAttribute('data-testid');
        },
      );
      check(
        'vault.credentialsOrdered',
        vaultRowIds.join('|') ===
          'vault-credential-cred-anthropic-console|vault-credential-cred-deepseek-api|vault-credential-cred-openai-oauth|vault-credential-cred-openai-work',
      );
      var vaultPills = allBySelector('.sb-vault-pill');
      check(
        'vault.statusLabels',
        vaultPills.length === 4 &&
          vaultPills.every(function (pill) {
            var icon = pill.querySelector('.ph');
            return (
              !!icon &&
              icon.getAttribute('aria-hidden') === 'true' &&
              (pill.textContent || '').trim().length > 0
            );
          }) &&
          textOf(byTestId('vault-credential-cred-anthropic-console')).indexOf('Expired') >= 0 &&
          textOf(byTestId('vault-credential-cred-openai-work')).indexOf('Missing') >= 0,
      );
      check(
        'vault.labelsAndExpiry',
        textOf(byTestId('vault-credential-cred-openai-oauth')).indexOf('Kind: OAuth token') >= 0 &&
          textOf(byTestId('vault-credential-cred-openai-oauth')).indexOf('Consent granted') >= 0 &&
          textOf(byTestId('vault-expiry-cred-deepseek-api')) === 'No recorded expiry' &&
          textOf(byTestId('vault-checked')).indexOf('Checked at') >= 0,
      );
      check(
        'vault.noAuthorityButtons',
        allBySelector('[data-testid="vault-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          textOf(byTestId('vault-readonly-note')).indexOf('carried forward') >= 0 &&
          textOf(byTestId('vault-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'vault.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only extension registry and provenance management view ---
      check(
        'extension.switcherPresent',
        !!byTestId('view-extensions') &&
          byTestId('view-extensions').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-extensions').click();
      await nextFrame();
      check(
        'extension.viewPresent',
        !!byTestId('extension-view') &&
          !byTestId('thread') &&
          byTestId('view-extensions').getAttribute('aria-pressed') === 'true',
      );
      var extensionRowIds = allBySelector('[data-testid^="extension-row-"]').map(function (node) {
        return node.getAttribute('data-testid');
      });
      check(
        'extension.installedMetadata',
        extensionRowIds.join('|') ===
          'extension-row-plugin-cache-warmer-0.3.0|extension-row-skill-diff-reviewer-1.2.0|extension-row-tool-lint-fix-0.9.3' &&
          contentOf(byTestId('extension-row-skill-diff-reviewer-1.2.0')).indexOf('Diff Reviewer') >=
            0 &&
          contentOf(byTestId('extension-row-skill-diff-reviewer-1.2.0')).indexOf('Type: Skill') >=
            0 &&
          contentOf(byTestId('extension-install-state-skill-diff-reviewer-1.2.0')).indexOf(
            'Installed (disabled)',
          ) >= 0 &&
          byTestId('extension-install-state-skill-diff-reviewer-1.2.0').getAttribute(
            'data-install-state',
          ) === 'installed_disabled',
      );
      check(
        'extension.activationAndReview',
        byTestId('extension-activation-skill-diff-reviewer-1.2.0').getAttribute(
          'data-activation-summary',
        ) === 'active' &&
          contentOf(byTestId('extension-activation-skill-diff-reviewer-1.2.0')).indexOf(
            'Activation: Active',
          ) >= 0 &&
          byTestId('extension-scope-skill-diff-reviewer-1.2.0-project-project-tidepool')
            .querySelector('.sb-ext-pill')
            .getAttribute('data-state') === 'active' &&
          contentOf(byTestId('extension-review-skill-diff-reviewer-1.2.0')).indexOf('Reviewed') >=
            0 &&
          contentOf(byTestId('extension-permission-summary-skill-diff-reviewer-1.2.0')) ===
            'Permissions (2): File read × 1, Network × 1',
      );
      check(
        'extension.provenanceAndTrust',
        contentOf(byTestId('extension-provenance-skill-diff-reviewer-1.2.0')).indexOf(
          'tidepool-publisher',
        ) >= 0 &&
          contentOf(byTestId('extension-provenance-skill-diff-reviewer-1.2.0')).indexOf(
            'Signers: tidepool-signer',
          ) >= 0 &&
          byTestId('extension-effective-trust-skill-diff-reviewer-1.2.0').getAttribute(
            'data-effective-trust',
          ) === 'verified' &&
          byTestId('extension-effective-trust-skill-diff-reviewer-1.2.0').getAttribute(
            'data-trust-forced',
          ) === 'false' &&
          byTestId('extension-effective-trust-plugin-cache-warmer-0.3.0').getAttribute(
            'data-effective-trust',
          ) === 'quarantined' &&
          byTestId('extension-effective-trust-plugin-cache-warmer-0.3.0').getAttribute(
            'data-trust-forced',
          ) === 'true' &&
          contentOf(byTestId('extension-effective-trust-plugin-cache-warmer-0.3.0')).indexOf(
            'forced by revocation',
          ) >= 0,
      );
      check(
        'extension.compatibilityAndAdvisories',
        contentOf(byTestId('extension-compatibility-skill-diff-reviewer-1.2.0')).indexOf(
          'Fully compatible',
        ) >= 0 &&
          contentOf(byTestId('extension-advisory-section')).indexOf(
            'Advisories and revocations (2)',
          ) >= 0 &&
          contentOf(byTestId('extension-advisory-advisory-001')).indexOf(
            'skill-diff-reviewer@1.2.0',
          ) >= 0 &&
          contentOf(byTestId('extension-advisory-revocation-001')).indexOf(
            'plugin-cache-warmer@0.3.0',
          ) >= 0 &&
          contentOf(
            byTestId('extension-advisory-match-plugin-cache-warmer-0.3.0-revocation-001'),
          ).indexOf('Critical') >= 0,
      );
      check(
        'extension.statusLabels',
        (function () {
          var pills = allBySelector('.sb-ext-pill');
          var labelsOk =
            pills.length > 0 &&
            pills.every(function (pill) {
              var icon = pill.querySelector('.ph');
              return (
                !!icon &&
                icon.getAttribute('aria-hidden') === 'true' &&
                contentOf(pill).trim().length > 0
              );
            });
          var activation = byTestId('extension-activation-skill-diff-reviewer-1.2.0');
          var activationIcon = activation && activation.querySelector('.ph');
          return (
            labelsOk &&
            !!activationIcon &&
            activationIcon.getAttribute('aria-hidden') === 'true' &&
            contentOf(activation).length > 0
          );
        })(),
      );
      check(
        'extension.noAuthorityButtons',
        allBySelector('[data-testid="extension-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          contentOf(byTestId('extension-readonly-note')).indexOf('carried forward') >= 0 &&
          contentOf(byTestId('extension-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'extension.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only security dashboard management view ---
      check(
        'security.switcherPresent',
        !!byTestId('view-security') &&
          byTestId('view-security').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-security').click();
      await nextFrame();
      check(
        'security.viewPresent',
        !!byTestId('security-view') &&
          !byTestId('thread') &&
          byTestId('view-security').getAttribute('aria-pressed') === 'true',
      );
      check(
        'security.summary',
        contentOf(byTestId('security-captured')).indexOf('Captured at') >= 0 &&
          contentOf(byTestId('security-entry-count')) === 'Recorded entries: 14' &&
          byTestId('security-truncated-state').getAttribute('data-truncated') === 'false' &&
          contentOf(byTestId('security-truncated-state')).indexOf(
            'Not truncated: all recorded entries are included.',
          ) >= 0 &&
          contentOf(byTestId('security-redaction-note')) ===
            'Audit detail payloads are not included in this read model.',
      );
      var securityCategoryIds = allBySelector('.sb-sec-category').map(function (node) {
        return node.getAttribute('data-testid');
      });
      check(
        'security.categoryOrderAndCounts',
        securityCategoryIds.join('|') ===
          'security-category-grants|security-category-approvals|security-category-credential_use|security-category-targets|security-category-authentication|security-category-blocked_actions|security-category-sandbox_violations|security-category-browser_remote_sessions|security-category-plugins_extensions|security-category-transfers|security-category-policy_changes' &&
          contentOf(byTestId('security-category-grants')).indexOf('Grants (2)') >= 0 &&
          contentOf(byTestId('security-category-approvals')).indexOf('Approvals (2)') >= 0 &&
          contentOf(byTestId('security-category-browser_remote_sessions')).indexOf(
            'Browser and remote sessions (2)',
          ) >= 0 &&
          contentOf(byTestId('security-category-policy_changes')).indexOf('Policy changes (1)') >=
            0,
      );
      var grantEntries = byTestId('security-category-grants').querySelectorAll(
        '[data-testid^="security-entry-"]',
      );
      check(
        'security.entriesAndOutcomes',
        grantEntries.length === 2 &&
          grantEntries[0].getAttribute('data-testid') === 'security-entry-4' &&
          grantEntries[1].getAttribute('data-testid') === 'security-entry-3' &&
          contentOf(byTestId('security-entry-4')).indexOf('#4 · Grant revoked') >= 0 &&
          contentOf(byTestId('security-entry-4')).indexOf(
            'Actor: owner · Target: grant-provider-tidepool',
          ) >= 0 &&
          byTestId('security-entry-4')
            .querySelector('.sb-sec-pill')
            .getAttribute('data-outcome') === 'revoked' &&
          contentOf(byTestId('security-entry-8')).indexOf('Denied') >= 0 &&
          contentOf(byTestId('security-entry-14')).indexOf('Intent') >= 0,
      );
      check(
        'security.emptyCategories',
        contentOf(byTestId('security-category-empty-plugins_extensions')) ===
          'No recorded entries in this category.' &&
          contentOf(byTestId('security-category-empty-transfers')) ===
            'No recorded entries in this category.',
      );
      check(
        'security.statusLabels',
        (function () {
          var pills = allBySelector('.sb-sec-pill');
          var labelsOk =
            pills.length > 0 &&
            pills.every(function (pill) {
              var icon = pill.querySelector('.ph');
              return (
                !!icon &&
                icon.getAttribute('aria-hidden') === 'true' &&
                contentOf(pill).trim().length > 0
              );
            });
          var state = byTestId('security-truncated-state');
          var stateIcon = state && state.querySelector('.ph');
          return (
            labelsOk &&
            !!stateIcon &&
            stateIcon.getAttribute('aria-hidden') === 'true' &&
            contentOf(state).length > 0
          );
        })(),
      );
      check(
        'security.noAuthorityButtons',
        allBySelector('[data-testid="security-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          contentOf(byTestId('security-readonly-note')).indexOf('carried forward') >= 0 &&
          contentOf(byTestId('security-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'security.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only analytics dashboard management view ---
      check(
        'analytics.switcherPresent',
        !!byTestId('view-analytics') &&
          byTestId('view-analytics').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-analytics').click();
      await nextFrame();
      check(
        'analytics.viewPresent',
        !!byTestId('analytics-view') &&
          !byTestId('thread') &&
          byTestId('view-analytics').getAttribute('aria-pressed') === 'true',
      );
      check(
        'analytics.summary',
        contentOf(byTestId('analytics-captured')).indexOf('Captured at') >= 0 &&
          contentOf(byTestId('analytics-window')).indexOf('Window:') >= 0 &&
          contentOf(byTestId('analytics-comparison')).indexOf('Comparison:') >= 0 &&
          contentOf(byTestId('analytics-filters')).indexOf('provider=deepseek-api') >= 0 &&
          contentOf(byTestId('analytics-filters')).indexOf('task_status=completed') >= 0 &&
          contentOf(byTestId('analytics-evidence-legend')).indexOf(
            'Unknown is never rendered as 0.',
          ) >= 0,
      );
      var analyticsCategoryIds = allBySelector('.sb-an-category').map(function (node) {
        return node.getAttribute('data-testid');
      });
      check(
        'analytics.categoryOrderAndLabels',
        analyticsCategoryIds.join('|') ===
          'analytics-category-overview|analytics-category-tasks|analytics-category-models|analytics-category-providers|analytics-category-agents|analytics-category-context|analytics-category-skills|analytics-category-tools|analytics-category-financial|analytics-category-optimization|analytics-category-system_resources' &&
          contentOf(byTestId('analytics-category-overview')).indexOf('Overview') >= 0 &&
          contentOf(byTestId('analytics-category-system_resources')).indexOf(
            'System resource use',
          ) >= 0,
      );
      check(
        'analytics.metricsAndEvidence',
        contentOf(byTestId('analytics-metric-overview-records')).indexOf('Records') >= 0 &&
          contentOf(byTestId('analytics-metric-overview-records')).indexOf('Measured') >= 0 &&
          contentOf(byTestId('analytics-metric-value-overview-records')) === '1280 count' &&
          contentOf(byTestId('analytics-metric-comparison-overview-records')) ===
            'Comparison: 1100 count' &&
          contentOf(byTestId('analytics-metric-value-overview-input_tokens')) === '145000 tokens' &&
          contentOf(byTestId('analytics-metric-comparison-overview-input_tokens')) ===
            'Comparison: 132000 tokens' &&
          byTestId('analytics-metric-system_resources-records').getAttribute('data-label') ===
            'unknown' &&
          contentOf(byTestId('analytics-metric-value-system_resources-records')) === 'Unknown' &&
          (function () {
            var pills = allBySelector('.sb-an-pill');
            return (
              pills.length > 0 &&
              pills.every(function (pill) {
                var icon = pill.querySelector('.ph');
                return (
                  !!icon &&
                  icon.getAttribute('aria-hidden') === 'true' &&
                  contentOf(pill).trim().length > 0
                );
              })
            );
          })(),
      );
      var analyticsBreakdownRows = byTestId(
        'analytics-category-breakdown-system_resources',
      ).querySelectorAll('.sb-an-breakdown');
      var analyticsUnknownBreakdown = byTestId(
        'analytics-breakdown-system_resources-resource:worker-16',
      );
      check(
        'analytics.breakdownRows',
        analyticsBreakdownRows.length === 16 &&
          !!analyticsUnknownBreakdown &&
          analyticsUnknownBreakdown.getAttribute('data-label') === 'unknown' &&
          contentOf(analyticsUnknownBreakdown).indexOf('resource:worker-16') >= 0 &&
          (function () {
            var value = analyticsUnknownBreakdown.querySelector('.sb-an-value');
            return !!value && contentOf(value) === 'Unknown';
          })(),
      );
      check(
        'analytics.truncatedStates',
        byTestId('analytics-category-truncated-system_resources').getAttribute('data-truncated') ===
          'true' &&
          contentOf(byTestId('analytics-category-truncated-system_resources')).indexOf(
            'Showing the first 16 breakdown rows; further rows are not included.',
          ) >= 0 &&
          byTestId('analytics-category-truncated-overview').getAttribute('data-truncated') ===
            'false' &&
          contentOf(byTestId('analytics-category-truncated-overview')).indexOf(
            'Not truncated: all recorded breakdown rows are included.',
          ) >= 0 &&
          (function () {
            var lines = allBySelector('.sb-an-status');
            return (
              lines.length === 11 &&
              lines.every(function (line) {
                var icon = line.querySelector('.ph');
                return (
                  !!icon &&
                  icon.getAttribute('aria-hidden') === 'true' &&
                  contentOf(line).length > 0
                );
              })
            );
          })(),
      );
      check(
        'analytics.noAuthorityButtons',
        allBySelector('[data-testid="analytics-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          contentOf(byTestId('analytics-readonly-note')).indexOf('Read-only analytics view') >= 0 &&
          contentOf(byTestId('analytics-readonly-note')).indexOf('no model or network request') >=
            0 &&
          contentOf(byTestId('analytics-readonly-note')).indexOf('carried forward') >= 0 &&
          contentOf(byTestId('analytics-readonly-note')).indexOf(
            'no interactive filter, export, edit or delete control exists',
          ) >= 0 &&
          contentOf(byTestId('analytics-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'analytics.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only scheduler management view ---
      check(
        'scheduler.switcherPresent',
        !!byTestId('view-scheduler') &&
          byTestId('view-scheduler').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-scheduler').click();
      await nextFrame();
      check(
        'scheduler.viewPresent',
        !!byTestId('scheduler-view') &&
          !byTestId('thread') &&
          byTestId('view-scheduler').getAttribute('aria-pressed') === 'true',
      );
      check(
        'scheduler.summary',
        contentOf(byTestId('scheduler-captured')).indexOf('Captured at') >= 0 &&
          contentOf(byTestId('scheduler-trigger-count')) === '3 recorded triggers' &&
          byTestId('scheduler-triggers-truncated').getAttribute('data-truncated') === 'false' &&
          contentOf(byTestId('scheduler-triggers-truncated')) ===
            'Not truncated: all recorded triggers are included.',
      );
      var schedulerTriggerIds = allBySelector('.sb-sc-trigger').map(function (node) {
        return node.getAttribute('data-testid');
      });
      check(
        'scheduler.triggerOrderAndStates',
        schedulerTriggerIds.join('|') ===
          'scheduler-trigger-trigger-nightly-audit|scheduler-trigger-trigger-noon-report|scheduler-trigger-trigger-weekly-digest' &&
          contentOf(byTestId('scheduler-trigger-state-trigger-nightly-audit')) === 'Enabled' &&
          contentOf(byTestId('scheduler-trigger-kind-trigger-nightly-audit')) === 'Recurring' &&
          contentOf(byTestId('scheduler-trigger-state-trigger-noon-report')) === 'Disabled' &&
          contentOf(byTestId('scheduler-trigger-kind-trigger-noon-report')) === 'One-time' &&
          contentOf(byTestId('scheduler-trigger-state-trigger-weekly-digest')) === 'Cancelled' &&
          contentOf(byTestId('scheduler-trigger-kind-trigger-weekly-digest')) === 'Interval',
      );
      check(
        'scheduler.scheduleFactsAndPlan',
        contentOf(byTestId('scheduler-trigger-timezone-trigger-nightly-audit')) ===
          'Europe/Berlin' &&
          contentOf(byTestId('scheduler-trigger-window-trigger-nightly-audit')) ===
            '180–300 minutes' &&
          contentOf(byTestId('scheduler-trigger-budget-total-trigger-nightly-audit')) ===
            '20000 tokens' &&
          contentOf(byTestId('scheduler-trigger-created-trigger-nightly-audit')) ===
            '2026-01-08 23:06 UTC' &&
          contentOf(byTestId('scheduler-trigger-last-slot-trigger-nightly-audit')) ===
            '2026-01-09 22:36 UTC' &&
          contentOf(byTestId('scheduler-plan-outcome-trigger-nightly-audit')).indexOf(
            'Would refuse (budget)',
          ) >= 0 &&
          contentOf(byTestId('scheduler-plan-scheduled-slot-trigger-nightly-audit')) ===
            'Scheduled slot: 2026-01-09 23:36 UTC' &&
          contentOf(byTestId('scheduler-plan-due-slots-trigger-nightly-audit')) === '1 due slot' &&
          contentOf(byTestId('scheduler-trigger-last-slot-trigger-noon-report')) ===
            'No slot processed yet.' &&
          contentOf(byTestId('scheduler-plan-outcome-trigger-weekly-digest')).indexOf(
            'Cancelled',
          ) >= 0,
      );
      var schedulerNightlyFirings = byTestId(
        'scheduler-firing-list-trigger-nightly-audit',
      ).querySelectorAll('.sb-sc-firing');
      var schedulerLatestFiring = byTestId('scheduler-firing-trigger-nightly-audit-1767998200');
      check(
        'scheduler.firingsAndOutcomes',
        schedulerNightlyFirings.length === 64 &&
          !!schedulerLatestFiring &&
          schedulerLatestFiring.getAttribute('data-outcome') === 'skipped_missed' &&
          contentOf(byTestId('scheduler-firing-outcome-trigger-nightly-audit-1767998200')).indexOf(
            'Skipped (missed)',
          ) >= 0 &&
          contentOf(byTestId('scheduler-firing-task-trigger-nightly-audit-1767998200')) ===
            'Task: None' &&
          contentOf(byTestId('scheduler-firing-debit-trigger-nightly-audit-1767998200')) ===
            'Debit: 0 tokens' &&
          contentOf(byTestId('scheduler-firings-truncated-trigger-nightly-audit')) ===
            'Showing the most recent 64 firings; older firings are not included.' &&
          byTestId('scheduler-firings-truncated-trigger-nightly-audit').getAttribute(
            'data-truncated',
          ) === 'true' &&
          contentOf(byTestId('scheduler-firings-empty-trigger-noon-report')) ===
            'No recorded firings for this trigger.' &&
          contentOf(byTestId('scheduler-firing-task-trigger-weekly-digest-1767996400')) ===
            'Task: trigger:16:project-tidepool:trigger-weekly-digest:1767996400',
      );
      check(
        'scheduler.pillsAndStatusIcons',
        (function () {
          var pills = allBySelector('.sb-sc-pill');
          var statusLines = allBySelector('.sb-sc-status');
          return (
            pills.length > 0 &&
            pills.every(function (pill) {
              var icon = pill.querySelector('.ph');
              return (
                !!icon &&
                icon.getAttribute('aria-hidden') === 'true' &&
                contentOf(pill).trim().length > 0
              );
            }) &&
            statusLines.length === 4 &&
            statusLines.every(function (line) {
              var icon = line.querySelector('.ph');
              return (
                !!icon && icon.getAttribute('aria-hidden') === 'true' && contentOf(line).length > 0
              );
            })
          );
        })(),
      );
      check(
        'scheduler.noAuthorityButtons',
        allBySelector('[data-testid="scheduler-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf('Read-only scheduler view') >= 0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf('no model or network request') >=
            0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf('carried forward') >= 0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf(
            'explicit host tick and dry run',
          ) >= 0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf(
            'no create, update, activate, pause, cancel, tick, dry-run, delete or edit control exists',
          ) >= 0 &&
          contentOf(byTestId('scheduler-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'scheduler.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only optimization management view ---
      check(
        'optimization.switcherPresent',
        !!byTestId('view-optimization') &&
          byTestId('view-optimization').getAttribute('aria-pressed') === 'false',
      );
      byTestId('view-optimization').click();
      await nextFrame();
      check(
        'optimization.viewPresent',
        !!byTestId('optimization-view') &&
          !byTestId('thread') &&
          byTestId('view-optimization').getAttribute('aria-pressed') === 'true',
      );
      check(
        'optimization.summary',
        contentOf(byTestId('optimization-captured')).indexOf('Captured at') >= 0 &&
          byTestId('optimization-mode').getAttribute('data-mode') === 'suggest' &&
          contentOf(byTestId('optimization-mode')) === 'Optimizer mode: Suggest' &&
          contentOf(byTestId('optimization-mode-note')).indexOf('Suggest is the default') >= 0 &&
          contentOf(byTestId('optimization-legend')).indexOf('Unknown is never rendered as 0') >=
            0 &&
          contentOf(byTestId('optimization-proposal-count')) === '3 recorded proposals' &&
          byTestId('optimization-proposals-truncated').getAttribute('data-truncated') === 'false' &&
          contentOf(byTestId('optimization-proposals-truncated')) ===
            'Not truncated: all recorded proposals are included.',
      );
      var optimizationProposalIds = allBySelector('.sb-opt-proposal').map(function (node) {
        return node.getAttribute('data-testid');
      });
      check(
        'optimization.proposalOrderAndStates',
        optimizationProposalIds.join('|') ===
          'optimization-proposal-proposal-instructions-dedupe|optimization-proposal-proposal-routing-guard|optimization-proposal-proposal-skills-refresh' &&
          contentOf(byTestId('optimization-proposal-status-proposal-instructions-dedupe')) ===
            'Adopted' &&
          contentOf(byTestId('optimization-proposal-target-proposal-instructions-dedupe')) ===
            'Instructions' &&
          contentOf(byTestId('optimization-proposal-risk-proposal-instructions-dedupe')) ===
            'Low' &&
          contentOf(byTestId('optimization-proposal-status-proposal-routing-guard')) ===
            'Deferred' &&
          contentOf(byTestId('optimization-proposal-target-proposal-routing-guard')) ===
            'Routing' &&
          contentOf(byTestId('optimization-proposal-risk-proposal-routing-guard')) === 'High' &&
          contentOf(byTestId('optimization-proposal-status-proposal-skills-refresh')) ===
            'Proposed' &&
          contentOf(byTestId('optimization-proposal-target-proposal-skills-refresh')) ===
            'Skills' &&
          contentOf(byTestId('optimization-proposal-risk-proposal-skills-refresh')) === 'Medium',
      );
      check(
        'optimization.metricsAndValues',
        contentOf(byTestId('optimization-metric-value-proposal-instructions-dedupe-baseline')) ===
          '120 count' &&
          contentOf(byTestId('optimization-metric-label-proposal-instructions-dedupe-baseline')) ===
            'Measured' &&
          contentOf(
            byTestId('optimization-metric-value-proposal-instructions-dedupe-expected-benefit'),
          ) === '35 percent' &&
          contentOf(
            byTestId('optimization-metric-label-proposal-instructions-dedupe-expected-benefit'),
          ) === 'Estimated' &&
          contentOf(
            byTestId('optimization-metric-value-proposal-instructions-dedupe-measured-benefit'),
          ) === '28 percent' &&
          contentOf(byTestId('optimization-metric-value-proposal-instructions-dedupe-overhead')) ===
            '1200 tokens' &&
          contentOf(byTestId('optimization-metric-label-proposal-instructions-dedupe-overhead')) ===
            'Calculated' &&
          contentOf(
            byTestId('optimization-metric-value-proposal-routing-guard-measured-benefit'),
          ) === 'Unknown' &&
          contentOf(byTestId('optimization-metric-value-proposal-skills-refresh-baseline')) ===
            '2400 tokens' &&
          contentOf(
            byTestId('optimization-metric-value-proposal-skills-refresh-expected-benefit'),
          ) === 'Unknown' &&
          contentOf(byTestId('optimization-metric-value-proposal-skills-refresh-overhead')) ===
            '600 tokens',
      );
      check(
        'optimization.checksApprovalRollback',
        contentOf(
          byTestId('optimization-check-outcome-proposal-instructions-dedupe-check-regression'),
        ).indexOf('Failed') >= 0 &&
          contentOf(
            byTestId('optimization-check-outcome-proposal-routing-guard-check-quality'),
          ).indexOf('Blocked') >= 0 &&
          contentOf(byTestId('optimization-checks-empty-proposal-skills-refresh')) ===
            'No regression checks recorded.' &&
          contentOf(byTestId('optimization-approval-state-proposal-instructions-dedupe')) ===
            'Approved' &&
          contentOf(byTestId('optimization-approval-actor-proposal-instructions-dedupe')) ===
            'Actor: owner' &&
          contentOf(byTestId('optimization-approval-state-proposal-skills-refresh')) ===
            'Pending' &&
          contentOf(byTestId('optimization-approval-actor-proposal-skills-refresh')) ===
            'Actor: None' &&
          contentOf(byTestId('optimization-rollback-available-proposal-instructions-dedupe')) ===
            'Rollback available: Yes' &&
          contentOf(byTestId('optimization-rollback-available-proposal-skills-refresh')) ===
            'Rollback available: No' &&
          contentOf(byTestId('optimization-updated-proposal-instructions-dedupe')) ===
            'Updated 2026-01-09 22:06 UTC' &&
          contentOf(byTestId('optimization-history-status-proposal-instructions-dedupe-3')).indexOf(
            'Adopted',
          ) >= 0 &&
          contentOf(byTestId('optimization-history-empty-proposal-skills-refresh')) ===
            'No recorded history.',
      );
      check(
        'optimization.pillsAndStatusIcons',
        (function () {
          var pills = allBySelector('.sb-opt-pill');
          var statusLines = allBySelector('.sb-opt-status');
          return (
            pills.length > 0 &&
            pills.every(function (pill) {
              var icon = pill.querySelector('.ph');
              return (
                !!icon &&
                icon.getAttribute('aria-hidden') === 'true' &&
                contentOf(pill).trim().length > 0
              );
            }) &&
            statusLines.length === 1 &&
            statusLines.every(function (line) {
              var icon = line.querySelector('.ph');
              return (
                !!icon && icon.getAttribute('aria-hidden') === 'true' && contentOf(line).length > 0
              );
            })
          );
        })(),
      );
      check(
        'optimization.noAuthorityButtons',
        allBySelector('[data-testid="optimization-view"] button').length === 0 &&
          countNoAuthorityButtons() === 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'Read-only optimization view',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'no model or network request',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf('carried forward') >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'proposal controls (approve, reject, defer, test, disable, roll back)',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'WP14 evaluation and regression backend',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'WP14 is not implemented (fixture-only read model)',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf(
            'no approve, reject, defer, test, disable, roll back, apply, edit, create or delete control exists',
          ) >= 0 &&
          contentOf(byTestId('optimization-readonly-note')).indexOf('Local simulation') >= 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();
      check(
        'optimization.backToConversation',
        !!byTestId('thread') &&
          byTestId('view-conversation').getAttribute('aria-pressed') === 'true',
      );

      // --- Read-only activity office view (WP17) ---
      check(
        'office.switcherPresent',
        !!byTestId('view-office') &&
          byTestId('view-office').getAttribute('aria-pressed') === 'false',
      );
      byTestId('scenario-goal').click();
      await nextFrame();
      byTestId('view-office').click();
      await nextFrame();
      check(
        'office.goalFloor',
        !!byTestId('task-view-office') &&
          textOf(byTestId('office-floor')).indexOf('project-tidepool') >= 0 &&
          textOf(byTestId('office-worker-lead:task-goal-verify')).indexOf('Blocked') >= 0 &&
          textOf(byTestId('office-worker-subagent:task-goal-verify:slot-audit')).indexOf(
            'Subagent',
          ) >= 0 &&
          textOf(byTestId('office-whiteboard')).indexOf('task-goal-build') >= 0 &&
          textOf(byTestId('office-deliveries')).indexOf('slot-check') >= 0,
      );
      byTestId('office-worker-subagent:task-goal-verify:slot-audit').click();
      await nextFrame();
      check(
        'office.workerSelection',
        textOf(byTestId('task-detail')).indexOf('Independent verification') >= 0 &&
          byTestId('office-worker-subagent:task-goal-verify:slot-audit').getAttribute(
            'aria-current',
          ) === 'true',
      );
      check(
        'office.workerDetail',
        textOf(byTestId('office-worker-detail')).indexOf('Subagent') >= 0 &&
          textOf(byTestId('office-worker-detail')).indexOf('Blocked') >= 0 &&
          textOf(byTestId('office-worker-detail-activity')) === 'blocked' &&
          textOf(byTestId('office-worker-detail-tool')) === 'Not recorded',
      );
      byTestId('scenario-eta').click();
      await nextFrame();
      check(
        'office.multiDeskAndWaiting',
        !byTestId('office-worker-lead:task-eta-paused') &&
          textOf(byTestId('office-waiting-count')) === 'Waiting off-screen: 1' &&
          textOf(byTestId('office-worker-lead:task-eta-deadline')).indexOf('Coffee') >= 0 &&
          textOf(byTestId('office-worker-lead:task-eta-unknown')).indexOf('Tea') >= 0 &&
          textOf(byTestId('office-ambient')).indexOf('Plant motion') >= 0 &&
          textOf(byTestId('office-ambient')).indexOf('Window motion') >= 0 &&
          byTestId('office-ambient').getAttribute('data-plant-motion') === 'true' &&
          byTestId('office-ambient').getAttribute('data-window-motion') === 'true' &&
          textOf(byTestId('office-whiteboard')).indexOf('No completed tasks.') >= 0,
      );
      var motionToggle = byTestId('office-motion-toggle');
      var motionRunning =
        !!motionToggle &&
        textOf(motionToggle).indexOf('Pause motion') >= 0 &&
        motionToggle.getAttribute('data-office-control') === 'motion' &&
        byTestId('task-view-office').getAttribute('data-office-motion') === 'running' &&
        byTestId('office-motion-state').getAttribute('data-office-motion') === 'running';
      if (motionToggle) {
        motionToggle.click();
        await nextFrame();
      }
      var motionPaused =
        byTestId('task-view-office').getAttribute('data-office-motion') === 'paused' &&
        textOf(byTestId('office-motion-toggle')).indexOf('Resume motion') >= 0 &&
        byTestId('office-motion-state').getAttribute('data-office-motion') === 'paused';
      byTestId('office-motion-toggle').click();
      await nextFrame();
      check(
        'office.motionControls',
        motionRunning &&
          motionPaused &&
          byTestId('task-view-office').getAttribute('data-office-motion') === 'running',
      );
      byTestId('scenario-question').click();
      await nextFrame();
      var replaySelect = byTestId('office-replay-point');
      var optionValues = replaySelect
        ? allBySelector('option')
            .filter(function (option) {
              return option.parentElement === replaySelect;
            })
            .map(function (option) {
              return option.value;
            })
        : [];
      var jumpLive = byTestId('office-jump-live');
      var liveReady =
        !!replaySelect &&
        replaySelect.getAttribute('data-office-control') === 'replay' &&
        optionValues.join(',') === 'live,1,2,3' &&
        !!jumpLive &&
        jumpLive.disabled === true &&
        textOf(byTestId('office-whiteboard')).indexOf('task-cache-question') >= 0 &&
        textOf(byTestId('office-replay-status')).indexOf('Live') >= 0;
      if (replaySelect) {
        replaySelect.value = '3';
        replaySelect.dispatchEvent(new Event('change', { bubbles: true }));
        await nextFrame();
      }
      var replayed =
        textOf(byTestId('office-replay-status')).indexOf('Replaying recorded point seq 3') >= 0 &&
        textOf(byTestId('office-whiteboard')).indexOf('No completed tasks.') >= 0 &&
        textOf(byTestId('office-worker-lead:task-cache-question')).indexOf('Working') >= 0 &&
        byTestId('office-jump-live').disabled === false;
      byTestId('office-jump-live').click();
      await nextFrame();
      check(
        'office.replayEarlierPoint',
        liveReady &&
          replayed &&
          textOf(byTestId('office-replay-status')).indexOf('Live') >= 0 &&
          textOf(byTestId('office-whiteboard')).indexOf('task-cache-question') >= 0 &&
          byTestId('office-jump-live').disabled === true,
      );
      check(
        'office.noSpeedControl',
        allBySelector('button').filter(function (button) {
          return /(2x|speed|fast-forward)/i.test(textOf(button));
        }).length === 0,
      );
      check('office.noAuthorityButtons', countNoAuthorityButtons() === 0);

      // --- App-wide achievements page and unlock notices (WP17) ---
      var profileEntry = byTestId('profile-entry');
      check(
        'achievements.profileEntry',
        !!profileEntry &&
          textOf(profileEntry).indexOf('Profile') >= 0 &&
          textOf(byTestId('profile-unseen-marker')).indexOf('2 unseen') >= 0 &&
          profileEntry.getAttribute('aria-expanded') === 'false',
      );
      if (profileEntry) {
        profileEntry.click();
        await nextFrame();
      }
      var menuSummary = textOf(byTestId('profile-summary'));
      var menuUnseen = textOf(byTestId('profile-menu-unseen'));
      var closeMenuButton = byTestId('close-profile-menu');
      if (closeMenuButton) {
        closeMenuButton.click();
        await nextFrame();
      }
      var menuClosedByButton = !byTestId('profile-menu') && document.activeElement === profileEntry;
      if (profileEntry) {
        profileEntry.click();
        await nextFrame();
      }
      var openButton = byTestId('open-achievements');
      if (openButton) {
        openButton.click();
        await nextFrame();
      }
      check(
        'achievements.profileMenu',
        menuSummary === '3 of 17 unlocked' &&
          menuUnseen.indexOf('Unseen achievements: 2') >= 0 &&
          menuClosedByButton &&
          !!byTestId('achievements-page') &&
          !byTestId('profile-menu') &&
          document.activeElement === byTestId('achievements-heading'),
      );
      var hiddenLeaksAbsent = [
        'Night Shift',
        'night-shift',
        'Curious Colleague',
        'curious-colleague',
        'Fine Print',
        'fine-print',
        'Red Button',
        'red-button',
        'Clean Recovery',
        'clean-recovery',
      ].every(function (name) {
        return (
          textOf(document.body).indexOf(name) < 0 &&
          document.documentElement.outerHTML.indexOf(name) < 0
        );
      });
      var maskedGoals = ['hidden_1', 'hidden_2', 'hidden_3', 'hidden_4', 'hidden_5'].every(
        function (slot) {
          return (
            textOf(byTestId('achievement-goal-' + slot)).indexOf('???') >= 0 &&
            textOf(byTestId('achievement-goal-' + slot)).indexOf('Locked') >= 0
          );
        },
      );
      check(
        'achievements.goals',
        allBySelector('[data-testid^="achievement-goal-"]').length === 17 &&
          textOf(byTestId('achievement-goal-first-light')).indexOf('Unlocked') >= 0 &&
          textOf(byTestId('achievement-progress-steady-hands')) === 'Progress 3 of 10' &&
          textOf(byTestId('achievement-progress-four-desks')) === 'Progress 2 of 4' &&
          !byTestId('achievement-progress-first-light') &&
          maskedGoals &&
          hiddenLeaksAbsent &&
          textOf(byTestId('achievement-goal-hidden_6')).indexOf('Time Traveller') >= 0 &&
          textOf(byTestId('achievement-goal-hidden_6')).indexOf('???') < 0,
      );
      var interactionList = byTestId('owner-interactions');
      check(
        'achievements.interactions',
        !!interactionList &&
          textOf(interactionList).indexOf('Inspect item') >= 0 &&
          textOf(interactionList).indexOf('Replay activity stream') >= 0 &&
          textOf(interactionList).indexOf('From seq 3 to seq 4') >= 0 &&
          textOf(interactionList).indexOf('???') < 0,
      );
      check('achievements.noAuthorityButtons', countNoAuthorityButtons() === 0);
      await sleep(260);
      var achievementsAxe = await runAxe('relay/dark/achievements');
      report.axe.achievements = achievementsAxe;
      report.axe.totalViolations += achievementsAxe.violations.length;
      check(
        'achievements.axe',
        !achievementsAxe.error && achievementsAxe.violations.length === 0,
        JSON.stringify(achievementsAxe),
      );
      var taskDetailBeforeSeen = textOf(byTestId('task-detail'));
      var markSeen = byTestId('achievements-mark-seen');
      if (markSeen) {
        markSeen.click();
        await nextFrame();
      }
      check(
        'achievements.markSeen',
        !byTestId('achievement-toast') &&
          !byTestId('profile-unseen-marker') &&
          textOf(profileEntry).indexOf('unseen') < 0 &&
          markSeen.disabled === true &&
          textOf(byTestId('achievements-unseen')).indexOf('Unseen achievements: 0') >= 0 &&
          textOf(byTestId('task-detail')) === taskDetailBeforeSeen,
      );
      byTestId('close-achievements').click();
      await nextFrame();
      byTestId('view-office').click();
      await nextFrame();
      var officeText = textOf(byTestId('task-view-office'));
      check(
        'achievements.officeFree',
        !!byTestId('task-view-office') &&
          officeText.indexOf('Achievement') < 0 &&
          officeText.indexOf('???') < 0 &&
          officeText.indexOf('First Light') < 0 &&
          !byTestId('achievements-page'),
      );
      byTestId('view-conversation').click();
      await nextFrame();

      // --- Estimated completion (ETA) over the recorded eta scenario ---
      byTestId('scenario-eta').click();
      await nextFrame();
      byTestId('view-list').click();
      await nextFrame();
      var etaListLine = textOf(byTestId('eta-task-eta-deadline'));
      check(
        'eta.listLines',
        /ETA ca\. (\d{1,2} [A-Za-z]{3} )?\d{2}:\d{2} \u00b7 Under 4 hours/.test(etaListLine) &&
          textOf(byTestId('eta-task-eta-unknown')).indexOf('ETA unknown') >= 0 &&
          textOf(byTestId('eta-task-eta-quota')).indexOf('No ETA while waiting for quota') >= 0 &&
          textOf(byTestId('eta-task-eta-paused')).indexOf('No ETA while paused') >= 0,
        etaListLine,
      );
      byTestId('list-task-task-eta-deadline').click();
      await nextFrame();
      var etaPrimary = textOf(byTestId('eta-primary')).trim();
      var etaMinutes = Number(etaPrimary.slice(-2));
      check(
        'eta.primaryOnGrid',
        /^ca\. (\d{1,2} [A-Za-z]{3} )?\d{2}:\d{2}$/.test(etaPrimary) && etaMinutes % 5 === 0,
        etaPrimary,
      );
      var etaLocalTime = new Intl.DateTimeFormat('en-GB', {
        hour: '2-digit',
        minute: '2-digit',
        hourCycle: 'h23',
      }).format(new Date(1768005600 * 1000));
      check(
        'eta.primaryMatchesLocalTime',
        etaPrimary.slice(-5) === etaLocalTime,
        etaPrimary + ' vs ' + etaLocalTime,
      );
      check(
        'eta.detailFacts',
        textOf(byTestId('eta-source')).trim() === 'Deadline' &&
          textOf(byTestId('eta-stage')).trim() === 'Under 4 hours' &&
          textOf(byTestId('eta-window')).toLowerCase().indexOf('no lower bound recorded') >= 0 &&
          textOf(byTestId('eta-zone')).trim().length > 0,
      );
      check(
        'eta.countdownClientSide',
        /^(about \d+ (min|h)|under 1 min)/.test(textOf(byTestId('eta-relative')).trim()) &&
          !byTestId('eta-relative').closest('[aria-live]'),
        textOf(byTestId('eta-relative')),
      );
      byTestId('view-board').click();
      await nextFrame();
      var etaBoardLine = textOf(byTestId('eta-task-eta-deadline'));
      byTestId('view-timeline').click();
      await nextFrame();
      var etaTimelineLine = textOf(byTestId('eta-task-eta-deadline'));
      check(
        'eta.sameAcrossViews',
        etaListLine === etaBoardLine && etaBoardLine === etaTimelineLine,
        etaListLine + ' | ' + etaBoardLine + ' | ' + etaTimelineLine,
      );
      byTestId('view-list').click();
      await nextFrame();
      byTestId('list-task-task-eta-quota').click();
      await nextFrame();
      check(
        'eta.reasonInsteadOfValue',
        textOf(byTestId('eta-primary')).trim() === 'No ETA while waiting for quota' &&
          textOf(byTestId('eta-quota-reset')).indexOf('Known reset at') >= 0 &&
          !byTestId('eta-relative') &&
          textOf(byTestId('eta-task-eta-quota')).indexOf('ca.') < 0,
      );
      byTestId('list-task-task-eta-deadline').click();
      await nextFrame();
      check(
        'eta.agentHintInspectorOnly',
        textOf(byTestId('eta-agent-hint')).indexOf('Agent estimate (advisory)') >= 0 &&
          textOf(byTestId('task-view-list')).indexOf('Agent estimate') < 0 &&
          textOf(byTestId('eta-primary')).trim() === etaPrimary,
      );
      var etaTexts = allBySelector('[data-eta]').map(textOf);
      check(
        'eta.noPercentTildeOrStatusBarField',
        etaTexts.length > 0 &&
          etaTexts.every(function (text) {
            return !/[~\u2248%]/.test(text);
          }) &&
          allBySelector('progress, meter, [role="progressbar"]').length === 0 &&
          !byTestId('status-bar').querySelector('[data-eta]') &&
          countNoAuthorityButtons() === 0,
      );
      byTestId('view-conversation').click();
      await nextFrame();

      // --- Layout presets over the coding scenario ---
      byTestId('scenario-coding').click();
      await nextFrame();
      pendingBefore = textOf(byTestId('pending-approval'));
      var layoutLatencies = [];
      for (var presetIndex = 0; presetIndex < 3; presetIndex += 1) {
        var preset = ['focus', 'control-center', 'workbench'][presetIndex];
        layoutLatencies.push(
          await measure(function () {
            byTestId('layout-preset-' + preset).click();
          }),
        );
        await nextFrame();
        check(
          'layout.' + preset + '.preserved',
          root.getAttribute('data-layout') === preset &&
            textOf(byTestId('pending-approval')) === pendingBefore &&
            byTestId('scenario-coding').getAttribute('aria-current') === 'true',
        );
        var statusBar = rectOf(byTestId('status-bar'));
        check(
          'layout.' + preset + '.statusBarInViewport',
          !!statusBar &&
            statusBar.height > 0 &&
            statusBar.y + statusBar.height <= window.innerHeight + 1,
          JSON.stringify(statusBar),
        );
        var nav = rectOf(byTestId('project-nav'));
        var conv = rectOf(byTestId('conversation'));
        var insp = rectOf(byTestId('inspector'));
        var ordered =
          !!nav &&
          !!conv &&
          !!insp &&
          (preset === 'workbench'
            ? nav.x < conv.x && conv.x < insp.x
            : preset === 'focus'
              ? conv.y < nav.y && conv.y < insp.y
              : insp.x < conv.x && conv.x < nav.x);
        check('layout.' + preset + '.order', ordered);
      }
      report.timings.layoutSwitchMs =
        layoutLatencies.reduce(function (a, b) {
          return a + b;
        }, 0) / layoutLatencies.length;

      // --- Keyboard: Ctrl+K palette, Esc dismissal, Ctrl+B panel toggle ---
      var keyboardStart = performance.now();
      fireKey(window, 'k', { ctrlKey: true });
      var paletteInput = await waitFor(
        function () {
          return document.getElementById('command-palette-input');
        },
        2000,
        'palette-input',
      );
      await nextFrame();
      report.timings.paletteOpenMs = Math.round((performance.now() - keyboardStart) * 10) / 10;
      check(
        'keyboard.ctrlKOpensPalette',
        !!document.querySelector('[role="dialog"][aria-label="Command palette"]') &&
          document.activeElement === paletteInput,
      );
      var tabEvent = fireKey(paletteInput, 'Tab');
      var shiftTabEvent = fireKey(paletteInput, 'Tab', { shiftKey: true });
      var paletteDialog = document.querySelector('[role="dialog"][aria-label="Command palette"]');
      check(
        'keyboard.paletteTabTrapped',
        tabEvent.defaultPrevented &&
          shiftTabEvent.defaultPrevented &&
          !!paletteDialog &&
          document.activeElement === paletteInput &&
          paletteDialog.contains(document.activeElement),
      );
      var firstOptionSelected =
        textOf(document.querySelector('[role="option"][data-selected="true"]')).length > 0;
      fireKey(paletteInput, 'ArrowDown');
      await nextFrame();
      var options = allBySelector('[role="option"]');
      check(
        'keyboard.paletteArrowNavigation',
        firstOptionSelected &&
          options.length > 1 &&
          options[1].getAttribute('data-selected') === 'true',
      );
      var escEvent = fireKey(paletteInput, 'Escape');
      await nextFrame();
      check(
        'keyboard.escDismissesPaletteOnly',
        escEvent.defaultPrevented &&
          !document.querySelector('[role="dialog"][aria-label="Command palette"]') &&
          textOf(byTestId('pending-approval')) === pendingBefore,
      );
      fireKey(window, 'b', { ctrlKey: true });
      await nextFrame();
      check(
        'keyboard.ctrlBTogglesProjects',
        byTestId('project-nav').hidden === true &&
          byTestId('toggle-left').getAttribute('aria-expanded') === 'false',
      );
      fireKey(window, 'b', { ctrlKey: true });
      await nextFrame();
      check(
        'keyboard.ctrlBRestoresProjects',
        byTestId('project-nav').hidden === false &&
          byTestId('toggle-left').getAttribute('aria-expanded') === 'true',
      );
      var idleEsc = fireKey(window, 'Escape');
      await nextFrame();
      check(
        'keyboard.escWithoutTransientIsInert',
        idleEsc.defaultPrevented === false &&
          textOf(byTestId('pending-approval')) === pendingBefore,
      );

      // --- Replay probes (signed cursor parity) ---
      check('replay.inspectorVisible', isVisible(byTestId('replay-probe-saved')));
      report.timings.replayProbeMs = await measure(function () {
        byTestId('replay-probe-saved').click();
      });
      check(
        'replay.savedCursor',
        textOf(byTestId('replay-success')).indexOf('3 events') >= 0 &&
          textOf(byTestId('replay-seq-list')) === '6, 7, 8' &&
          textOf(byTestId('replay-success')).indexOf('No gaps or duplicates') >= 0 &&
          allBySelector('[data-testid="resync-banner"]').length === 0,
      );
      byTestId('replay-probe-tampered').click();
      await nextFrame();
      check(
        'replay.tamperedFailsClosed',
        byTestId('replay-resync') &&
          byTestId('replay-resync').getAttribute('data-resync-reason') ===
            'interface_cursor_tampered' &&
          byTestId('resync-banner') &&
          byTestId('resync-banner').getAttribute('data-resync-reason') ===
            'interface_cursor_tampered' &&
          !byTestId('replay-success'),
      );

      // --- Reduced motion simulation ---
      await openSettings('motion');
      byTestId('reduce-motion-sim').click();
      await nextFrame();
      check(
        'motion.simulatedReducedMotion',
        root.getAttribute('data-reduce-motion') === 'true' &&
          textOf(byTestId('motion-state')).indexOf('Reduced motion active') >= 0,
      );
      await closeSettings();
      await clickSetting('reduce-motion-sim');
      check('motion.restored', root.getAttribute('data-reduce-motion') === 'false');

      // --- Scenario end states (fixture simulation) ---
      byTestId('scenario-question').click();
      await nextFrame();
      check(
        'endstates.questionReady',
        root.getAttribute('data-scenario-sim') === 'question-ready' &&
          textOf(byTestId('ask-sample-question')) === 'Ask sample question' &&
          textOf(byTestId('simulated-answer')).indexOf('No simulated answer yet.') >= 0,
      );
      byTestId('ask-sample-question').click();
      await nextFrame();
      check(
        'endstates.questionStreaming',
        root.getAttribute('data-scenario-sim') === 'question-streaming' &&
          byTestId('ask-sample-question').disabled === true &&
          textOf(byTestId('simulation-status')) === 'Answer started (simulation)',
      );
      await waitFor(
        function () {
          return byTestId('answer-chunk-2');
        },
        5000,
        'question-chunk-2',
      );
      await nextFrame();
      var answerChunks = allBySelector('[data-testid^="answer-chunk-"]');
      var answerText = answerChunks
        .map(function (chunk) {
          return textOf(chunk);
        })
        .join(' ');
      check(
        'endstates.questionAnswered',
        root.getAttribute('data-scenario-sim') === 'question-answered' &&
          answerChunks.length === 3 &&
          answerText ===
            'The fixture configuration sets a 60-second cache lifetime in src/config.js. This answer is recorded fixture text, not a live model response.' &&
          textOf(byTestId('simulation-status')) === 'Answer complete (simulation)' &&
          textOf(byTestId('ask-sample-question')) === 'Replay answer' &&
          allBySelector('section[aria-label="Grouped activity"]').length === 1 &&
          textOf(byTestId('project-nav')).indexOf('Tidepool') >= 0,
        JSON.stringify({ chunks: answerChunks.length, text: answerText.slice(0, 80) }),
      );
      check('endstates.questionNoAuthorityButtons', countNoAuthorityButtons() === 0);
      await clickSetting('reduce-motion-sim');
      byTestId('ask-sample-question').click();
      await nextFrame();
      check(
        'endstates.questionReducedMotionInstant',
        root.getAttribute('data-scenario-sim') === 'question-answered' &&
          allBySelector('[data-testid^="answer-chunk-"]').length === 3 &&
          textOf(byTestId('simulation-status')) === 'Answer complete (simulation)',
      );
      await clickSetting('reduce-motion-sim');

      byTestId('scenario-coding').click();
      await nextFrame();
      var codingPendingBefore = textOf(byTestId('pending-approval'));
      var codingFilesBefore = textOf(byTestId('changed-files'));
      check(
        'endstates.codingPending',
        root.getAttribute('data-scenario-sim') === 'coding-pending' &&
          codingPendingBefore.indexOf('Waiting for your decision. No edits yet.') >= 0 &&
          !!byTestId('review-request-open'),
      );
      byTestId('review-request-open').click();
      await nextFrame();
      var reviewDialog = byTestId('approval-review-dialog');
      check(
        'endstates.reviewDialogOpen',
        !!reviewDialog &&
          reviewDialog.getAttribute('role') === 'dialog' &&
          reviewDialog.getAttribute('aria-modal') === 'true' &&
          document.activeElement === reviewDialog &&
          textOf(byTestId('review-diff')).indexOf('TTL = 60') >= 0 &&
          textOf(byTestId('review-removed')) === '- export const TTL = 60;' &&
          textOf(byTestId('review-added')) === '+ export const TTL = 30;' &&
          countNoAuthorityButtons() === 0,
        JSON.stringify({ open: !!reviewDialog }),
      );
      byTestId('review-file-1').click();
      await nextFrame();
      check(
        'endstates.reviewSwitchesDiff',
        byTestId('review-diff').getAttribute('data-file') === 'test/cache.js' &&
          textOf(byTestId('review-removed')) === '- expect(TTL).toBe(60);' &&
          textOf(byTestId('review-added')) === '+ expect(TTL).toBe(30);' &&
          byTestId('review-file-1').getAttribute('aria-pressed') === 'true',
      );
      var reviewEsc = fireKey(reviewDialog, 'Escape');
      await nextFrame();
      check(
        'endstates.reviewEscapeKeepsPending',
        reviewEsc.defaultPrevented &&
          !byTestId('approval-review-dialog') &&
          root.getAttribute('data-scenario-sim') === 'coding-pending' &&
          textOf(byTestId('pending-approval')) === codingPendingBefore &&
          document.activeElement === byTestId('review-request-open'),
      );
      byTestId('review-request-open').click();
      await nextFrame();
      byTestId('review-dismiss').click();
      await nextFrame();
      check(
        'endstates.reviewDismissKeepsPending',
        !byTestId('approval-review-dialog') &&
          root.getAttribute('data-scenario-sim') === 'coding-pending' &&
          textOf(byTestId('pending-approval')) === codingPendingBefore,
      );
      byTestId('review-request-open').click();
      await nextFrame();
      byTestId('review-deny').click();
      await nextFrame();
      check(
        'endstates.codingDenied',
        root.getAttribute('data-scenario-sim') === 'coding-denied' &&
          textOf(byTestId('coding-simulation-state')) ===
            'Request denied. Both files are unchanged.' &&
          textOf(byTestId('changed-files')) === codingFilesBefore &&
          !byTestId('review-request-open'),
      );
      byTestId('scenario-coding').click();
      await nextFrame();
      check(
        'endstates.codingResetsOnScenarioChange',
        root.getAttribute('data-scenario-sim') === 'coding-pending' &&
          !!byTestId('review-request-open'),
      );
      byTestId('review-request-open').click();
      await nextFrame();
      byTestId('review-approve').click();
      await nextFrame();
      check(
        'endstates.codingApproved',
        root.getAttribute('data-scenario-sim') === 'coding-approved' &&
          textOf(byTestId('coding-simulation-state')) ===
            'Approved once. Both changes applied in the simulation.' &&
          textOf(byTestId('simulation-status')) === 'Simulated edit applied: no files written' &&
          !byTestId('review-request-open'),
      );

      byTestId('scenario-goal').click();
      await nextFrame();
      check(
        'endstates.goalBlocked',
        root.getAttribute('data-scenario-sim') === 'goal-blocked' &&
          textOf(byTestId('goal-gate')) === 'Blocked by prerequisite' &&
          byTestId('goal-gate').getAttribute('data-gate-state') === 'blocked' &&
          byTestId('complete-prerequisite').disabled === false &&
          byTestId('run-verification').disabled === true,
      );
      byTestId('complete-prerequisite').click();
      await nextFrame();
      check(
        'endstates.goalPrerequisiteSatisfied',
        root.getAttribute('data-scenario-sim') === 'goal-ready-to-verify' &&
          textOf(byTestId('goal-gate')) === 'Ready to verify' &&
          textOf(byTestId('goal-gate-task-goal-build-task-goal-verify')).indexOf(
            'Satisfied (simulation)',
          ) >= 0 &&
          byTestId('complete-prerequisite').disabled === true &&
          byTestId('run-verification').disabled === false &&
          textOf(byTestId('dependencies')).indexOf('Blocked') >= 0,
      );
      byTestId('run-verification').click();
      await nextFrame();
      check(
        'endstates.goalComplete',
        root.getAttribute('data-scenario-sim') === 'goal-complete' &&
          textOf(byTestId('goal-gate')) === 'Goal complete' &&
          byTestId('complete-prerequisite').disabled === true &&
          byTestId('run-verification').disabled === true &&
          textOf(byTestId('simulation-status')) === 'Goal complete (simulation)',
      );
      check('endstates.goalNoAuthorityButtons', countNoAuthorityButtons() === 0);
      byTestId('scenario-question').click();
      await nextFrame();
      check(
        'endstates.scenarioSwitchResetsSimulation',
        root.getAttribute('data-scenario-sim') === 'question-ready' &&
          textOf(byTestId('simulation-status')) === '',
      );

      // --- Round 29 subscription plan quota usage display ---
      var quotaNote = 'Plan quota usage is approximate and may be imprecise.';
      var headerChip = byTestId('session-quota-chip');
      var composerChip = byTestId('composer-quota-chip');
      check(
        'quotaUsage.compactChip',
        contentOf(headerChip) === '3% 5h used · 0.2% Weekly used' &&
          contentOf(composerChip) === '3% 5h used · 0.2% Weekly used' &&
          headerChip.getAttribute('title') === quotaNote &&
          (headerChip.getAttribute('aria-label') || '').indexOf('Quota usage: 3% 5h used') >= 0 &&
          (headerChip.getAttribute('aria-label') || '').indexOf('may be imprecise') >= 0 &&
          !!headerChip.querySelector('.ph') &&
          headerChip.querySelector('.ph').getAttribute('aria-hidden') === 'true',
      );
      check(
        'quotaUsage.noPriceOnSubscription',
        !byTestId('session-model-price') &&
          !byTestId('composer-model-price') &&
          textOf(document.body).indexOf('$3.00') < 0 &&
          textOf(document.body).indexOf('1M input') < 0,
      );
      var quotaDetail = byTestId('model-quota-detail');
      check(
        'quotaUsage.detailFields',
        !!quotaDetail &&
          contentOf(quotaDetail).indexOf('Reported · Provider-reported plan usage') >= 0 &&
          contentOf(quotaDetail).indexOf('2026-01-10 00:05 UTC') >= 0 &&
          contentOf(quotaDetail).indexOf('Reset at 2026-01-10 01:06 UTC') >= 0 &&
          contentOf(quotaDetail).indexOf(quotaNote) >= 0,
      );
      var modelSelect = byTestId('composer-model-select');
      modelSelect.value = 'openai-personal';
      modelSelect.dispatchEvent(new Event('change', { bubbles: true }));
      await nextFrame();
      check(
        'quotaUsage.accountSwitch',
        contentOf(byTestId('session-quota-chip')) === '92% 5h used · 100% Weekly used' &&
          byTestId('session-quota-chip').getAttribute('data-quota-tone') === 'exhausted' &&
          contentOf(byTestId('model-quota-detail')).indexOf('No reset recorded') >= 0 &&
          !byTestId('session-model-price'),
      );
      modelSelect.value = 'anthropic-key';
      modelSelect.dispatchEvent(new Event('change', { bubbles: true }));
      await nextFrame();
      check(
        'quotaUsage.apiKeyPrice',
        contentOf(byTestId('session-model-price')) === '$3.00 / 1M input · $15.00 / 1M output' &&
          contentOf(byTestId('composer-model-price')) === '$3.00 / 1M input · $15.00 / 1M output' &&
          !byTestId('session-quota-chip') &&
          !byTestId('composer-quota-chip') &&
          !byTestId('quota-window-list') &&
          contentOf(byTestId('model-detail-price')) ===
            'Price: $3.00 / 1M input · $15.00 / 1M output',
      );
      modelSelect.value = 'openai-work';
      modelSelect.dispatchEvent(new Event('change', { bubbles: true }));
      await nextFrame();
      check(
        'quotaUsage.accountRestored',
        contentOf(byTestId('session-quota-chip')) === '3% 5h used · 0.2% Weekly used' &&
          !byTestId('session-model-price'),
      );

      // --- Automated accessibility across every palette and appearance ---
      for (var familyIndex = 0; familyIndex < FAMILIES.length; familyIndex += 1) {
        for (var appearanceIndex = 0; appearanceIndex < APPEARANCES.length; appearanceIndex += 1) {
          var family = FAMILIES[familyIndex];
          var appearance = APPEARANCES[appearanceIndex];
          await clickSetting('family-' + family);
          await clickSetting('appearance-' + appearance);
          byTestId('scenario-coding').click();
          await nextFrame();
          // Theme buttons animate colour over the 140 ms feedback motion;
          // axe samples computed colours, so wait for the transition to settle.
          await sleep(260);
          var themeResult = await runAxe(family + '/' + appearance);
          themeResult.family = family;
          themeResult.appearance = appearance;
          report.axe.themes.push(themeResult);
          report.axe.totalViolations += themeResult.violations.length;
          check(
            'axe.' + family + '.' + appearance,
            !themeResult.error &&
              themeResult.violations.length === 0 &&
              root.getAttribute('data-family') === family &&
              root.getAttribute('data-resolved') === appearance,
            JSON.stringify(themeResult),
          );
        }
      }
      await clickSetting('family-relay');
      await clickSetting('appearance-dark');
      byTestId('replay-probe-tampered').click();
      await nextFrame();
      await sleep(260);
      var resyncAxe = await runAxe('relay/dark/resync');
      report.axe.resync = resyncAxe;
      report.axe.totalViolations += resyncAxe.violations.length;
      check(
        'axe.resyncState',
        !resyncAxe.error && resyncAxe.violations.length === 0,
        JSON.stringify(resyncAxe),
      );
      byTestId('scenario-question').click();
      await nextFrame();
      check(
        'replay.scenarioSwitchClearsResync',
        allBySelector('[data-testid="resync-banner"]').length === 0,
      );

      // --- Hidden reasoning and network boundary ---
      var resources = [];
      if (typeof performance.getEntriesByType === 'function') {
        resources = performance.getEntriesByType('resource').map(function (entry) {
          return 'resource:' + entry.name;
        });
      }
      var observedRequests = state.requests.concat(resources);
      var externalRequests = observedRequests.filter(function (entry) {
        return !isLocalUrl(entry.slice(entry.indexOf(':') + 1));
      });
      var bodyText = textOf(document.body);
      var html = document.documentElement.outerHTML;
      check('privacy.hiddenReasoningAbsentFromText', bodyText.indexOf(HIDDEN_MARKER) < 0);
      check('privacy.hiddenReasoningAbsentFromDom', html.indexOf(HIDDEN_MARKER) < 0);
      externalRequestCount = externalRequests.length;
      report.privacy.observedRequestSamples = observedRequests.length;
      report.privacy.externalRequests = externalRequests;
      report.privacy.observedRequestPrefixes = observedRequests.slice(0, 6);
      check(
        'privacy.noRuntimeRequests',
        externalRequests.length === 0,
        JSON.stringify(externalRequests),
      );
      report.privacy.hiddenReasoningCharacters = bodyText.length;
      report.privacy.finalDomNodes = document.querySelectorAll('*').length;
    } catch (error) {
      report.fatal = String((error && error.stack) || error);
    }

    var failed = checks.filter(function (entry) {
      return !entry.ok;
    });
    report.summary = { total: checks.length, failed: failed.length };
    report.ok =
      report.fatal === null &&
      failed.length === 0 &&
      report.axe.totalViolations === 0 &&
      report.axe.themes.length === 8 &&
      externalRequestCount === 0 &&
      state.errors.length === 0 &&
      state.consoleErrors.length === 0;
    window.__IMPKEEPER_SMOKE_REPORT__ = report;

    if (typeof window.__impkeeperSmokeTransport === 'function') {
      try {
        window.__impkeeperSmokeTransport(report);
      } catch {
        document.title = 'SMOKE_TRANSPORT_FAILED';
      }
    } else if (
      window.__TAURI_INTERNALS__ &&
      typeof window.__TAURI_INTERNALS__.invoke === 'function'
    ) {
      try {
        await window.__TAURI_INTERNALS__.invoke('desktop_smoke_report', {
          report: JSON.stringify(report),
        });
      } catch {
        document.title = 'SMOKE_REPORT_FAILED';
      }
    }
  }

  function start() {
    run().catch(function (error) {
      try {
        document.title = 'SMOKE_DRIVER_FAILED';
        window.__IMPKEEPER_SMOKE_REPORT__ = {
          schema: 'impkeeper.desktop-smoke.v1',
          ok: false,
          fatal: String((error && error.stack) || error),
        };
        if (typeof window.__impkeeperSmokeTransport === 'function') {
          window.__impkeeperSmokeTransport(window.__IMPKEEPER_SMOKE_REPORT__);
        }
      } catch {
        document.title = 'SMOKE_DRIVER_CRASHED';
      }
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start, { once: true });
  } else {
    start();
  }
})();
