import { describe, expect, it } from 'vitest';
import {
  LIVE_PAYLOAD_INVALID,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LIVE_RECOMMENDATION_REQUEST_INVALID,
  LIVE_RECOMMENDATION_SELECTION_INVALID,
  LIVE_RECOMMENDATION_TASK_ID_INVALID,
  buildLiveRecommendationPreviewRequest,
  parseLiveRecommendationResponse,
  previewLiveRecommendation,
  type LiveRecommendationPreviewBody,
} from '../src/index';

const PROJECT = 'project-a';
const TASK = 'task-preview-1';

function pick(overrides: Record<string, unknown> = {}) {
  return {
    provider: 'anthropic',
    account_id: 'acct-a',
    model: 'model-b',
    model_version: 'v1',
    effort: 'medium',
    route_class: 'official',
    reason: 'rule_automatic_preference',
    effort_rationale: 'configured_route_effort',
    ...overrides,
  };
}

function alternate(rank = 2, overrides: Record<string, unknown> = {}) {
  return {
    rank,
    provider: 'mistral',
    account_id: 'acct-a',
    model: 'model-c',
    model_version: 'v1',
    effort: 'medium',
    route_class: 'official',
    quality_tier: 4,
    cost_micros: 200,
    quota_stage: 'normal',
    ...overrides,
  };
}

function excluded(overrides: Record<string, unknown> = {}) {
  return {
    provider: 'deepseek',
    account_id: 'acct-a',
    model: 'model-d',
    model_version: 'v1',
    effort: 'medium',
    route_class: 'official',
    reasons: ['consent_required'],
    ...overrides,
  };
}

function record(overrides: Record<string, unknown> = {}) {
  return {
    contract_version: 3,
    recommendation_version: 1,
    task_id: TASK,
    workload_class: 'unknown',
    basis: 'rule_based',
    evidence_class: 'unknown',
    route_mode: 'automatic',
    outcome: 'recommended',
    selection_source: 'recommendation',
    manual_selection_wins: true,
    recommended: pick(),
    manual_selection: null,
    alternates: [alternate()],
    excluded: [excluded()],
    estimated_cost_micros: null,
    estimated_tokens: null,
    estimate_evidence_class: 'unknown',
    ...overrides,
  };
}

function noCandidate(overrides: Record<string, unknown> = {}) {
  return record({
    outcome: 'no_candidate',
    recommended: null,
    alternates: [],
    selection_source: 'none',
    ...overrides,
  });
}

function wrapper(recordValue: unknown = record()) {
  return {
    contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
    project_id: PROJECT,
    recommendation: recordValue,
  };
}

function candidate(provider: string, model: string) {
  return {
    provider,
    account_id: 'acct-a',
    model,
    model_version: 'v1',
    effort: 'medium',
    route_class: 'official',
    experimental_opted_in: false,
    external: true,
    consented: true,
    manual_selected: false,
    supports_tools: true,
    supports_structured: true,
    context_tokens: 200000,
    quality_tier: 4,
    subscription: false,
    available: true,
    breaker_open: false,
    persistent_fault: false,
    quota: { label: 'reported', limit: 100, used: 0, reset_at: null },
    cost_micros: 200,
    fallback_billed: false,
    disclosure_refused: false,
  };
}

function previewInputs(overrides: Record<string, unknown> = {}) {
  return JSON.stringify({
    strategy_enabled: true,
    candidates: [candidate('anthropic', 'model-b'), candidate('mistral', 'model-c')],
    requirements: {
      route_mode: 'automatic',
      policy: 'standard',
      local_only: false,
      allowed_providers: [],
      pinned_provider: null,
      pinned_model: null,
      requires_tools: false,
      requires_structured: false,
      min_context_tokens: 0,
      budget_remaining_micros: 600,
      paid_fallback_authorized: false,
    },
    ...overrides,
  });
}

function reply(status: number, body: unknown) {
  return {
    ok: status >= 200 && status < 300,
    status,
    text: async () => JSON.stringify(body),
  };
}

describe('live recommendation preview parser', () => {
  it('parses the accepted wrapper and record', () => {
    const parsed = parseLiveRecommendationResponse(wrapper(), PROJECT, TASK);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(parsed.value.contract_version).toBe(LIVE_PRODUCT_API_CONTRACT_VERSION);
    expect(parsed.value.project_id).toBe(PROJECT);
    const parsedRecord = parsed.value.recommendation;
    expect(parsedRecord.task_id).toBe(TASK);
    expect(parsedRecord.outcome).toBe('recommended');
    expect(parsedRecord.recommended?.provider).toBe('anthropic');
    expect(parsedRecord.recommended?.effort).toBe('medium');
    expect(parsedRecord.recommended?.reason).toBe('rule_automatic_preference');
    expect(parsedRecord.recommended?.effort_rationale).toBe('configured_route_effort');
    expect(parsedRecord.estimated_cost_micros).toBeNull();
    expect(parsedRecord.estimated_tokens).toBeNull();
    expect(parsedRecord.estimate_evidence_class).toBe('unknown');
    expect(parsedRecord.alternates[0]?.rank).toBe(2);
    expect(parsedRecord.excluded[0]?.reasons).toEqual(['consent_required']);
  });

  it('parses a pick with no effort and the effort_unknown rationale', () => {
    const parsed = parseLiveRecommendationResponse(
      wrapper(
        record({
          recommended: pick({ effort: null, effort_rationale: 'effort_unknown' }),
        }),
      ),
      PROJECT,
      TASK,
    );
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(parsed.value.recommendation.recommended?.effort).toBeNull();
    expect(parsed.value.recommendation.recommended?.effort_rationale).toBe('effort_unknown');
  });

  it('parses a manual selection echo without changing the advisory pick', () => {
    const parsed = parseLiveRecommendationResponse(
      wrapper(
        record({
          selection_source: 'manual_selection',
          manual_selection: { provider: 'mistral', model: 'model-c', effort: 'high' },
        }),
      ),
      PROJECT,
      TASK,
    );
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(parsed.value.recommendation.selection_source).toBe('manual_selection');
    expect(parsed.value.recommendation.manual_selection).toEqual({
      provider: 'mistral',
      model: 'model-c',
      effort: 'high',
    });
    expect(parsed.value.recommendation.recommended?.provider).toBe('anthropic');
  });

  it('parses a safe no-candidate record and never invents a pick', () => {
    const parsed = parseLiveRecommendationResponse(wrapper(noCandidate()), PROJECT, TASK);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(parsed.value.recommendation.recommended).toBeNull();
    expect(parsed.value.recommendation.alternates).toEqual([]);
    expect(parsed.value.recommendation.selection_source).toBe('none');
    expect(parsed.value.recommendation.basis).toBe('rule_based');
    expect(parsed.value.recommendation.evidence_class).toBe('unknown');
  });

  it('keeps known estimates as recorded and allows a recorded zero only for a known class', () => {
    const parsed = parseLiveRecommendationResponse(
      wrapper(
        record({
          estimated_cost_micros: 0,
          estimated_tokens: null,
          estimate_evidence_class: 'preliminary',
        }),
      ),
      PROJECT,
      TASK,
    );
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(parsed.value.recommendation.estimated_cost_micros).toBe(0);
    expect(parsed.value.recommendation.estimated_tokens).toBeNull();
    expect(parsed.value.recommendation.estimate_evidence_class).toBe('preliminary');
  });

  it('fails closed on every wrapper, record, relation and estimate drift', () => {
    const invalid: unknown[] = [
      // Wrapper drift.
      { ...wrapper(), contract_version: 31 },
      { ...wrapper(), project_id: 'project-b' },
      { ...wrapper(), extra: true },
      { contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION, project_id: PROJECT },
      // Record key, version, task echo and token drift.
      wrapper(record({ contract_version: 2 })),
      wrapper(record({ recommendation_version: 2 })),
      wrapper(record({ task_id: 'task-other' })),
      wrapper(record({ task_id: 'bad task' })),
      wrapper(record({ workload_class: null })),
      wrapper(record({ extra: true })),
      wrapper(
        (() => {
          const value = record();
          delete (value as Record<string, unknown>).estimated_tokens;
          return value;
        })(),
      ),
      // Fixed vocabulary drift, including prototype-chain names.
      wrapper(record({ basis: 'toString' })),
      wrapper(record({ evidence_class: 'certain' })),
      wrapper(record({ route_mode: 'fast' })),
      wrapper(record({ selection_source: 'auto' })),
      wrapper(record({ estimate_evidence_class: 'guessed' })),
      wrapper(record({ recommended: pick({ effort: 'turbo' }) })),
      wrapper(record({ recommended: pick({ route_class: 'private' }) })),
      wrapper(record({ recommended: pick({ reason: 'rule_lowest_cost' }) })),
      wrapper(record({ recommended: pick({ reason: 'toString' }) })),
      wrapper(record({ recommended: pick({ effort_rationale: 'configured' }) })),
      wrapper(
        record({ manual_selection: { provider: 'mistral', model: 'model-c', effort: 'high' } }),
      ),
      // Relation breaks.
      wrapper(record({ manual_selection_wins: false })),
      wrapper(record({ selection_source: 'pinned' })),
      wrapper(record({ recommended: pick({ reason: 'rule_lower_cost' }) })),
      wrapper(record({ recommended: pick({ effort: null }) })),
      wrapper(
        record({
          recommended: pick({ effort: null, effort_rationale: 'configured_route_effort' }),
        }),
      ),
      wrapper(record({ recommended: null })),
      wrapper(record({ basis: 'history_based' })),
      // Alternates.
      wrapper(record({ alternates: [alternate(3)] })),
      wrapper(record({ alternates: [alternate(2, { provider: 'anthropic', model: 'model-b' })] })),
      wrapper(record({ alternates: [alternate(2), alternate(2)] })),
      wrapper(record({ alternates: [alternate(2), alternate(3, { model: 'model-c' })] })),
      wrapper(record({ alternates: [alternate(2, { quota_stage: 'unknown' })] })),
      wrapper(record({ alternates: [alternate(2, { quality_tier: 256 })] })),
      // Excluded.
      wrapper(record({ excluded: [excluded({ reasons: [] })] })),
      wrapper(record({ excluded: [excluded({ reasons: ['unknown_reason'] })] })),
      wrapper(
        record({ excluded: [excluded({ reasons: ['quota_exhausted', 'consent_required'] })] }),
      ),
      wrapper(record({ excluded: [excluded({ provider: 'mistral', model: 'model-c' })] })),
      wrapper(record({ excluded: [excluded({ provider: 'anthropic', model: 'model-b' })] })),
      wrapper(
        record({
          excluded: [
            excluded({ provider: 'openai', model: 'model-z' }),
            excluded({ provider: 'deepseek', model: 'model-d' }),
          ],
        }),
      ),
      // Estimates.
      wrapper(record({ estimated_cost_micros: 1200 })),
      wrapper(record({ estimated_tokens: 0 })),
      wrapper(record({ estimate_evidence_class: 'preliminary' })),
      wrapper(
        record({
          estimate_evidence_class: 'preliminary',
          estimated_cost_micros: -1,
        }),
      ),
      wrapper(
        record({
          estimate_evidence_class: 'preliminary',
          estimated_tokens: 1.5,
        }),
      ),
      // No-candidate relation breaks.
      wrapper(noCandidate({ recommended: pick() })),
      wrapper(noCandidate({ alternates: [alternate()] })),
      wrapper(noCandidate({ selection_source: 'recommendation' })),
      wrapper(noCandidate({ basis: 'history_based', evidence_class: 'developing' })),
      wrapper(noCandidate({ evidence_class: 'developing' })),
      wrapper(
        noCandidate({ manual_selection: { provider: 'mistral', model: 'model-c', effort: null } }),
      ),
    ];
    for (const value of invalid) {
      expect(parseLiveRecommendationResponse(value, PROJECT, TASK)).toEqual({
        ok: false,
        label: LIVE_PAYLOAD_INVALID,
      });
    }
    expect(parseLiveRecommendationResponse(wrapper(), 'bad project', TASK)).toEqual({
      ok: false,
      label: LIVE_PAYLOAD_INVALID,
    });
    expect(parseLiveRecommendationResponse(wrapper(), PROJECT, 'bad task')).toEqual({
      ok: false,
      label: LIVE_PAYLOAD_INVALID,
    });
  });
});

describe('live recommendation preview request builder', () => {
  it('builds the bounded body with optional inputs and the manual selection', () => {
    const built = buildLiveRecommendationPreviewRequest({
      taskId: TASK,
      previewInputsText: previewInputs({ workload_class: null, estimate: null }),
      selection: { provider: 'mistral', model: 'model-c', effort: 'high' },
    });
    expect(built.ok).toBe(true);
    if (!built.ok) {
      return;
    }
    expect(built.body).toEqual({
      task_id: TASK,
      workload_class: null,
      strategy_enabled: true,
      candidates: [candidate('anthropic', 'model-b'), candidate('mistral', 'model-c')],
      requirements: {
        route_mode: 'automatic',
        policy: 'standard',
        local_only: false,
        allowed_providers: [],
        pinned_provider: null,
        pinned_model: null,
        requires_tools: false,
        requires_structured: false,
        min_context_tokens: 0,
        budget_remaining_micros: 600,
        paid_fallback_authorized: false,
      },
      estimate: null,
      manual_selection: { provider: 'mistral', model: 'model-c', effort: 'high' },
    });
  });

  it('omits the manual selection and optional keys when they are unset', () => {
    const built = buildLiveRecommendationPreviewRequest({
      taskId: TASK,
      previewInputsText: previewInputs(),
      selection: { provider: '  ', model: '', effort: '' },
    });
    expect(built.ok).toBe(true);
    if (!built.ok) {
      return;
    }
    expect(Object.hasOwn(built.body, 'manual_selection')).toBe(false);
    expect(Object.hasOwn(built.body, 'workload_class')).toBe(false);
    expect(Object.hasOwn(built.body, 'estimate')).toBe(false);
    expect(Object.keys(built.body).sort()).toEqual([
      'candidates',
      'requirements',
      'strategy_enabled',
      'task_id',
    ]);
  });

  it('omits the manual effort key when only provider and model are set', () => {
    const built = buildLiveRecommendationPreviewRequest({
      taskId: TASK,
      previewInputsText: previewInputs(),
      selection: { provider: 'anthropic', model: 'model-b', effort: '' },
    });
    expect(built.ok).toBe(true);
    if (!built.ok) {
      return;
    }
    expect(built.body.manual_selection).toEqual({ provider: 'anthropic', model: 'model-b' });
    expect(Object.hasOwn(built.body.manual_selection as Record<string, unknown>, 'effort')).toBe(
      false,
    );
  });

  it('refuses invalid task ids, inputs and manual selections before any request', () => {
    const base = {
      previewInputsText: previewInputs(),
      selection: { provider: '', model: '', effort: '' },
    };
    expect(buildLiveRecommendationPreviewRequest({ ...base, taskId: '' })).toEqual({
      ok: false,
      label: LIVE_RECOMMENDATION_TASK_ID_INVALID,
    });
    expect(buildLiveRecommendationPreviewRequest({ ...base, taskId: 'bad task' })).toEqual({
      ok: false,
      label: LIVE_RECOMMENDATION_TASK_ID_INVALID,
    });
    expect(buildLiveRecommendationPreviewRequest({ ...base, taskId: 'x'.repeat(65) })).toEqual({
      ok: false,
      label: LIVE_RECOMMENDATION_TASK_ID_INVALID,
    });
    // The composer task-id bound is stricter than the route's 128-character token.
    expect(buildLiveRecommendationPreviewRequest({ ...base, taskId: 'task.with:colon' })).toEqual({
      ok: false,
      label: LIVE_RECOMMENDATION_TASK_ID_INVALID,
    });
    const requestRefusals = [
      'not json',
      '[]',
      'null',
      JSON.stringify({ ...JSON.parse(previewInputs()), task_id: TASK }),
      JSON.stringify({ ...JSON.parse(previewInputs()), manual_selection: null }),
      JSON.stringify({ ...JSON.parse(previewInputs()), captured_at: 1 }),
      JSON.stringify({ candidates: [], requirements: {} }),
      JSON.stringify({ ...JSON.parse(previewInputs()), strategy_enabled: 'yes' }),
      JSON.stringify({ ...JSON.parse(previewInputs()), candidates: {} }),
      JSON.stringify({
        ...JSON.parse(previewInputs()),
        candidates: Array.from({ length: 65 }, () => candidate('anthropic', 'model-b')),
      }),
      JSON.stringify({ ...JSON.parse(previewInputs()), requirements: [] }),
      JSON.stringify({ ...JSON.parse(previewInputs()), workload_class: 'bad class' }),
      JSON.stringify({ ...JSON.parse(previewInputs()), estimate: 'unknown' }),
      JSON.stringify({
        ...JSON.parse(previewInputs()),
        candidates: [candidate('anthropic', 'x'.repeat(40000))],
      }),
    ];
    for (const previewInputsText of requestRefusals) {
      expect(
        buildLiveRecommendationPreviewRequest({
          taskId: TASK,
          previewInputsText,
          selection: base.selection,
        }),
      ).toEqual({ ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID });
    }
    const selectionRefusals = [
      { provider: 'anthropic', model: '', effort: '' },
      { provider: '', model: 'model-b', effort: '' },
      { provider: '', model: '', effort: 'high' },
      { provider: 'anthropic', model: 'model-b', effort: 'turbo' },
      { provider: 'bad provider', model: 'model-b', effort: '' },
      { provider: 'anthropic', model: 'bad model', effort: '' },
    ];
    for (const selection of selectionRefusals) {
      expect(
        buildLiveRecommendationPreviewRequest({
          taskId: TASK,
          previewInputsText: previewInputs(),
          selection,
        }),
      ).toEqual({ ok: false, label: LIVE_RECOMMENDATION_SELECTION_INVALID });
    }
  });
});

describe('live recommendation preview request', () => {
  const body: LiveRecommendationPreviewBody = { task_id: TASK, strategy_enabled: true };

  it('sends one same-origin POST with the CSRF header and parses the answer', async () => {
    const calls: Array<{ url: string; init: RequestInit }> = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return reply(200, wrapper());
    }) as unknown as typeof fetch;
    const result = await previewLiveRecommendation({
      apiBase: '',
      projectId: PROJECT,
      taskId: TASK,
      body,
      csrfToken: 'csrf-token',
      fetchImpl,
    });
    expect(result.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/recommendation/preview`);
    expect(calls[0]!.init.method).toBe('POST');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-CSRF-Token': 'csrf-token',
    });
    expect(JSON.parse(String(calls[0]!.init.body))).toEqual(body);
  });

  it('sends one same-origin POST with a relative api base prefix', async () => {
    const urls: string[] = [];
    const fetchImpl = (async (url: string) => {
      urls.push(url);
      return reply(200, wrapper());
    }) as unknown as typeof fetch;
    const result = await previewLiveRecommendation({
      apiBase: '/impkeeper/',
      projectId: PROJECT,
      taskId: TASK,
      body,
      csrfToken: 'csrf-token',
      fetchImpl,
    });
    expect(result.ok).toBe(true);
    expect(urls).toEqual([`/impkeeper/api/v1/projects/${PROJECT}/recommendation/preview`]);
  });

  it('maps refusals, malformed answers and transport failures without retrying', async () => {
    const cases: Array<{ status: number; answer: unknown; label: string }> = [
      {
        status: 400,
        answer: { error: 'adaptive_task_recommendation' },
        label: 'adaptive_task_recommendation',
      },
      { status: 400, answer: { error: 'invalid_body' }, label: 'invalid_body' },
      { status: 403, answer: { error: 'owner_required' }, label: 'owner_required' },
      { status: 403, answer: { error: 'project not allowed' }, label: 'project not allowed' },
      { status: 403, answer: { error: 'route_not_allowed' }, label: 'route_not_allowed' },
      {
        status: 401,
        answer: { error: 'session expired or revoked' },
        label: 'session expired or revoked',
      },
      { status: 503, answer: { error: 'source_unavailable' }, label: 'source_unavailable' },
      { status: 201, answer: wrapper(), label: LIVE_PAYLOAD_INVALID },
      { status: 500, answer: { error: 'internal error' }, label: LIVE_PAYLOAD_INVALID },
      {
        status: 200,
        answer: { contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION },
        label: LIVE_PAYLOAD_INVALID,
      },
    ];
    for (const testCase of cases) {
      let calls = 0;
      const fetchImpl = (async () => {
        calls += 1;
        return reply(testCase.status, testCase.answer);
      }) as unknown as typeof fetch;
      const result = await previewLiveRecommendation({
        apiBase: '',
        projectId: PROJECT,
        taskId: TASK,
        body,
        csrfToken: 'csrf-token',
        fetchImpl,
      });
      expect(result).toEqual({ ok: false, label: testCase.label });
      expect(calls).toBe(1);
    }
    let calls = 0;
    const brokenFetch = (async () => {
      calls += 1;
      return { ok: true, status: 200, text: async () => 'not json' };
    }) as unknown as typeof fetch;
    expect(
      await previewLiveRecommendation({
        apiBase: '',
        projectId: PROJECT,
        taskId: TASK,
        body,
        csrfToken: 'csrf-token',
        fetchImpl: brokenFetch,
      }),
    ).toEqual({ ok: false, label: LIVE_PAYLOAD_INVALID });
    expect(calls).toBe(1);
    let networkCalls = 0;
    const offlineFetch = (async () => {
      networkCalls += 1;
      throw new TypeError('offline');
    }) as unknown as typeof fetch;
    expect(
      await previewLiveRecommendation({
        apiBase: '',
        projectId: PROJECT,
        taskId: TASK,
        body,
        csrfToken: 'csrf-token',
        fetchImpl: offlineFetch,
      }),
    ).toEqual({ ok: false, label: 'network_error' });
    expect(networkCalls).toBe(1);
    let baseCalls = 0;
    const baseFetch = (async () => {
      baseCalls += 1;
      return reply(200, wrapper());
    }) as unknown as typeof fetch;
    expect(
      await previewLiveRecommendation({
        apiBase: 'https://evil.example',
        projectId: PROJECT,
        taskId: TASK,
        body,
        csrfToken: 'csrf-token',
        fetchImpl: baseFetch,
      }),
    ).toEqual({ ok: false, label: 'interface_live_api_base' });
    expect(baseCalls).toBe(0);
  });
});
