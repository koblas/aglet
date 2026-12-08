"""Models the G1 harness can drive.

A model answers one request: given the system prompt, the conversation so
far and the tool definitions, it returns one assistant response as a dict:

    {"content": [block, ...], "stop_reason": str, "model": str, "usage": dict}

Blocks are plain dicts in the Messages API shape (`text`, `tool_use`,
`thinking`, ...). The harness appends `content` to the conversation unchanged,
which the API needs for thinking blocks.

- `ClaudeModel` calls the Messages API. The `anthropic` package is imported
  only when one is built, so the stub path needs nothing but the standard
  library. The key comes from the environment (ANTHROPIC_API_KEY or an
  `ant auth login` profile); the harness never reads or records it.
- `ReplayModel` returns canned responses in order and ignores its input. It is
  the stub for tests and CI, and it replays a recorded run (`from_record`).
"""

import json

DEFAULT_MODEL = "claude-opus-5-5"


class ModelError(Exception):
    """The model could not answer (API failure, refusal handled elsewhere)."""


class ClaudeModel:
    def __init__(self, model=DEFAULT_MODEL, effort="high", max_tokens=64000, fallbacks=None):
        try:
            import anthropic  # noqa: PLC0415 - lazy on purpose, see module doc
        except ImportError as e:
            raise ModelError(
                "the anthropic package is not installed: run the harness with "
                "`uv run --with anthropic python3 g1/harness/harness.py ...`"
            ) from e
        self._anthropic = anthropic
        self.client = anthropic.Anthropic()
        self.model = model
        self.effort = effort
        self.max_tokens = max_tokens
        self.fallbacks = fallbacks

    def describe(self):
        return {
            "kind": "claude",
            "id": self.model,
            "effort": self.effort,
            "max_tokens": self.max_tokens,
            "thinking": "adaptive (default; not configurable on this model)",
            "fallbacks": self.fallbacks,
            "api_seed": None,
            "sdk_version": getattr(self._anthropic, "__version__", None),
        }

    def respond(self, system, messages, tools):
        params = dict(
            model=self.model,
            max_tokens=self.max_tokens,
            # The guide is a large, fixed system prompt: cache the growing
            # prefix (tools, system, earlier turns) on every request.
            cache_control={"type": "ephemeral"},
            system=system,
            tools=tools,
            messages=messages,
            output_config={"effort": self.effort},
        )
        try:
            if self.fallbacks:
                stream = self.client.beta.messages.stream(
                    betas=["server-side-fallback-2026-07-01"],
                    fallbacks=self.fallbacks,
                    **params,
                )
            else:
                stream = self.client.messages.stream(**params)
            with stream as s:
                msg = s.get_final_message()
        except self._anthropic.APIStatusError as e:
            raise ModelError(f"API error {e.status_code}: {e.message}") from e
        except self._anthropic.APIConnectionError as e:
            raise ModelError(f"API connection error: {e}") from e
        return {
            "content": [b.model_dump(mode="json", exclude_none=True) for b in msg.content],
            "stop_reason": msg.stop_reason,
            "model": msg.model,
            "usage": msg.usage.model_dump(mode="json", exclude_none=True),
        }


class ReplayModel:
    """Returns `responses` in order. Runs out → ModelError."""

    def __init__(self, responses, model_id="replay"):
        self.responses = list(responses)
        self.model_id = model_id
        self.calls = 0

    def describe(self):
        return {"kind": "replay", "id": self.model_id, "responses": len(self.responses)}

    def respond(self, system, messages, tools):
        if self.calls >= len(self.responses):
            raise ModelError("replay model has no response left")
        r = self.responses[self.calls]
        self.calls += 1
        return {
            "content": json.loads(json.dumps(r["content"])),
            "stop_reason": r.get("stop_reason", "end_turn"),
            "model": self.model_id,
            "usage": {},
        }

    @classmethod
    def from_record(cls, record):
        """Replay the model side of a recorded run (one JSON file of `harness.py run`)."""
        responses = [
            {"content": m["content"], "stop_reason": m.get("stop_reason", "end_turn")}
            for m in record["transcript"]["messages"]
            if m["role"] == "assistant"
        ]
        return cls(responses, model_id=f"replay:{record['model']['id']}")


# Helpers to script a stub model.

_ids = iter(range(1, 1 << 30))


def tool_use(name, **inp):
    return {"type": "tool_use", "id": f"toolu_stub_{next(_ids)}", "name": name, "input": inp}


def turn(*calls, text="Done."):
    """One round of a scripted model: a response calling `calls`, then one ending the turn."""
    out = []
    if calls:
        out.append({"content": list(calls), "stop_reason": "tool_use"})
    out.append({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn"})
    return out


def write_files(files):
    return [tool_use("write_file", path=p, content=c) for p, c in files.items()]
