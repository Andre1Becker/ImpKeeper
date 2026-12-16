#!/usr/bin/env python3
"""Run 2b fixture scenarios against both candidate adapter contracts."""
import json
from pathlib import Path

from adapter_contract import AnthropicAdapter, OpenAIAdapter, bounded_backoff, route_decision
import fixture_server

CANARY = fixture_server.CANARY_KEY


def collect(adapter, case):
    events = list(adapter.stream({"model": "fixture-model", "messages": [{"role": "user", "content": "hi"}]}, fixture_case=case))
    return events


def run():
    srv, base = fixture_server.start_server()
    results = []
    adapters = [OpenAIAdapter(base, CANARY), AnthropicAdapter(base, CANARY)]
    try:
        for adapter in adapters:
            # stream_text
            ev = collect(adapter, "stream_text")
            types = [e["type"] for e in ev]
            assert types == ["text_delta", "text_delta", "usage", "done"], (adapter.name, types)
            assert "".join(e["text"] for e in ev if e["type"] == "text_delta") == "Hello"
            usage = [e for e in ev if e["type"] == "usage"][0]
            assert usage["input_tokens"] == 12 and usage["output_tokens"] == 3 and usage["total_tokens"] == 15, usage
            assert usage["source"] == "reported"
            assert ev[-1]["stop_reason"] == "stop"
            results.append({"adapter": adapter.name, "case": "stream_text", "ok": True, "events": types, "usage": usage})

            # tool_call
            ev = collect(adapter, "tool_call")
            types = [e["type"] for e in ev]
            tool = [e for e in ev if e["type"] == "tool_call"]
            assert len(tool) == 1 and tool[0]["name"] == "read_report"
            assert tool[0]["arguments_json"] == {"path": "test-report.txt"}
            assert tool[0]["id"] in ("call_1", "toolu_1")
            assert ev[-1]["type"] == "done" and ev[-1]["stop_reason"] == "tool_use", ev
            results.append({"adapter": adapter.name, "case": "tool_call", "ok": True, "events": types, "tool": tool[0]})

            # rate_limited with retry-after
            ev = collect(adapter, "rate_limited_retry_after")
            assert len(ev) == 1 and ev[0]["kind"] == "rate_limited"
            assert ev[0]["retry_after_s"] == 12 and ev[0]["reset_at"] is None
            results.append({"adapter": adapter.name, "case": "rate_limited_retry_after", "ok": True, "error": ev[0]})

            # unknown reset: no retry-after
            ev = collect(adapter, "rate_limited_unknown")
            assert len(ev) == 1 and ev[0]["kind"] == "rate_limited"
            assert ev[0]["retry_after_s"] is None and ev[0]["reset_at"] is None
            decision = route_decision(ev)
            assert decision["action"] == "wait" and 0 < decision["wait_s"] <= 60
            # deterministic bounded backoff sample
            waits = [bounded_backoff(i, rng=__import__("random").Random(i)) for i in range(5)]
            assert all(0 < w <= 60 for w in waits)
            results.append({"adapter": adapter.name, "case": "rate_limited_unknown", "ok": True, "error": ev[0],
                            "decision": decision, "bounded_backoff_sample": waits})

            # exhausted budget / quota
            ev = collect(adapter, "quota_exhausted")
            assert len(ev) == 1 and ev[0]["kind"] == "quota_exhausted"
            decision = route_decision(ev)
            assert decision == {"action": "wait", "wait_reason": "waitingForQuota"}
            before = len(fixture_server.REQUEST_LOG)
            decision_authorized = route_decision(ev, paid_fallback_authorized=True)
            assert decision_authorized["action"] == "fallback"
            assert len(fixture_server.REQUEST_LOG) == before  # routing decision itself sends nothing
            results.append({"adapter": adapter.name, "case": "quota_exhausted", "ok": True, "error": ev[0],
                            "decision": decision, "authorized_decision": decision_authorized})

            # malformed stream
            ev = collect(adapter, "malformed")
            assert ev and ev[-1]["type"] == "error" and ev[-1]["kind"] == "malformed", (adapter.name, ev)
            assert not any(e["type"] == "done" for e in ev)
            results.append({"adapter": adapter.name, "case": "malformed", "ok": True, "events": [e["type"] for e in ev], "error": ev[-1]})

            # mid-stream disconnect / partial stream
            ev = collect(adapter, "disconnect")
            assert len(ev) >= 1 and ev[-1]["type"] == "error" and ev[-1]["kind"] in ("disconnected", "malformed"), (adapter.name, ev)
            assert not any(e["type"] == "done" for e in ev)
            results.append({"adapter": adapter.name, "case": "disconnect", "ok": True, "events": [e["type"] for e in ev], "terminal_error": ev[-1]})

            # auth error with canary echoed by provider; sanitize
            ev = collect(adapter, "auth_error")
            assert len(ev) == 1 and ev[0]["kind"] == "auth_revoked", (adapter.name, ev)
            blob = json.dumps(ev)
            assert CANARY not in blob, f"{adapter.name}: canary leaked into normalized event"
            results.append({"adapter": adapter.name, "case": "auth_error", "ok": True, "error": ev[0], "canary_in_event": False})

            # timeout
            import time
            start = time.monotonic()
            ev = list(adapter.stream({"model": "fixture-model"}, fixture_case="timeout", timeout=0.4))
            elapsed = round(time.monotonic() - start, 3)
            assert len(ev) == 1 and ev[0]["kind"] == "timeout", (adapter.name, ev)
            assert elapsed < 1.2, elapsed
            results.append({"adapter": adapter.name, "case": "timeout", "ok": True, "elapsed_s": elapsed, "error": ev[0]})

        # Global sanitization checks over all results and server request log.
        all_json = json.dumps(results)
        assert CANARY not in all_json, "canary leaked into results/events"
        log_text = json.dumps(fixture_server.REQUEST_LOG)
        assert CANARY not in log_text, "canary leaked into request log"
        results.append({
            "adapter": "all",
            "case": "sanitization_scan",
            "ok": True,
            "canary_in_results": False,
            "canary_in_request_log": False,
            "request_log_entries": len(fixture_server.REQUEST_LOG),
        })
    finally:
        srv.shutdown()
    out = Path(__file__).resolve().parent / "observed-results.json"
    out.write_text(json.dumps(results, indent=2))
    for r in results:
        print("PASS", r["adapter"], r["case"])
    print(f"\nAll {len(results)} checks passed. Results written to {out}")


if __name__ == "__main__":
    run()
