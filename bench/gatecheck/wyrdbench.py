"""WyrdBench's twelve authoring tasks as a gatecheck target (M31.7, ADR-0039).

Can models other than one write Wyrd? Each row of MODELS is a function of this module,
named for the row, so a gatecheck run names a model as `python:wyrdbench:claude_opus_5_5`.
Given a task's input, `{"task": <name>, "condition": "cold" | "card"}`, the function holds
the conversation G1 holds (bench/learnability.wy): the system prompt, with the one-page
card under `card`; the task; then, for up to five rounds, the model's program judged and
what is still wrong with it handed back. `judge.wy` judges with G1's own functions, so every
prompt is G1's word for word. The function returns the trial: how it ended, in which round,
what it cost, and the last program the model wrote, which gatecheck's `command` grader
(grade.py) judges again on its own.

What differs from G1, and why:

- The model is reached through gatecheck's providers, so the assistant turn handed back is
  the reply's text. G1 hands back every content block, a model's thinking included.
- Costs come from the usage each response reports, read as it arrives, at the prices in
  MODELS. That covers Gemini's thinking tokens, which gatecheck and Kinescope do not count
  yet. A model is not asked again once its next request could take its spending past its
  budget, as in G1.

The run is recorded with Kinescope (`gatecheck run --record`) and replays offline from the
recording to the same results. The judge and the toolchain are local and deterministic, and
the meter reads the replayed responses as it read the live ones.
"""

from __future__ import annotations

import functools
import json
import os
import subprocess
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import TYPE_CHECKING, Any, TypedDict

if TYPE_CHECKING:
    import httpx
    from gatecheck.providers.base import Provider
    from gatecheck.types import Completion

HERE = Path(__file__).resolve().parent
BENCH = HERE.parent
TASKS = BENCH / "learnability-tasks.json"
CARD = BENCH / "learnability-card.md"
JUDGE = HERE / "judge.wy"

#: As G1 asks: up to five rounds, and at most 8000 output tokens a reply.
ROUNDS = 5
MAX_TOKENS = 8000
#: How long one request may take, in seconds, as G1's run allowed (`--net-timeout 600`).
TIMEOUT_S = 600


class Row(TypedDict):
    """A model a run can name, and what it is held to.

    Attributes:
        provider: The gatecheck provider that reaches it: `anthropic`, `gemini`, `openai`,
            or `ollama`.
        model: Its id with that provider.
        prices: Dollars per million tokens, input and output (thinking included).
        budget: What one run may spend on it, in dollars; 0 for a model that costs nothing.
        options: What each request asks of it, in the provider's own names.
    """

    provider: str
    model: str
    prices: tuple[float, float]
    budget: float
    options: dict[str, int]


class Usage(TypedDict):
    """What one response says it used.

    Attributes:
        input: Tokens in, cached ones included.
        output: Tokens out, thinking included.
        cut_off: Whether the reply stopped at the output limit.
    """

    input: int
    output: int
    cut_off: bool


#: A model asked a conversation, giving back its reply and that reply's usage.
Ask = Callable[[list[dict[str, str]]], tuple[str, Usage]]

#: The models a run can name. Prices are dollars per million tokens, input and output
#: (thinking included), from each provider's published price list on 2026-11-30. The budget
#: is what one run may spend on that model, in dollars.
MODELS: dict[str, Row] = {
    "claude_opus_5_5": {
        "provider": "anthropic",
        "model": "claude-opus-5-5",
        "prices": (4.00, 20.00),
        "budget": 2.00,
        "options": {"max_tokens": MAX_TOKENS},
    },
    "gemini_3_8_flash": {
        "provider": "gemini",
        "model": "gemini-3.8-flash",
        "prices": (0.75, 3.75),
        "budget": 1.50,
        "options": {"max_tokens": MAX_TOKENS},
    },
    "gpt_6_2_sol": {
        "provider": "openai",
        "model": "gpt-6.2-sol",
        "prices": (2.00, 10.00),
        "budget": 1.00,
        # OpenAI's reasoning models take this in place of `max_tokens`, which they refuse.
        "options": {"max_completion_tokens": MAX_TOKENS},
    },
    "qwen2_5_1_5b": {
        "provider": "ollama",
        "model": "qwen2.5:1.5b-instruct",
        "prices": (0.0, 0.0),
        "budget": 0.0,
        # Ollama's own names: a context long enough for five rounds, and G1's output limit.
        "options": {"num_ctx": 32768, "num_predict": MAX_TOKENS},
    },
}


def __getattr__(name: str) -> Callable[[dict[str, str]], Completion]:
    """Give `python:wyrdbench:<row>` its target: a trial on that row's model.

    Args:
        name: The row's name in MODELS.

    Returns:
        The row's gatecheck target.

    Raises:
        AttributeError: If no row has that name.
    """
    if name in MODELS:
        return functools.partial(target, name)
    raise AttributeError(f"module 'wyrdbench' has no attribute {name!r}")


def __dir__() -> list[str]:
    """List the module's names, a target for each row of MODELS among them.

    Returns:
        The names, sorted.
    """
    return sorted([*globals(), *MODELS])


# --- The tasks and the judge -----------------------------------------------------------


@functools.cache
def tasks() -> dict[str, dict[str, Any]]:
    """Read the authoring tasks of WyrdBench's suite.

    Returns:
        Each authoring task in bench/learnability-tasks.json, by name.
    """
    suite = json.loads(TASKS.read_text(encoding="utf-8"))
    return {task["name"]: task for task in suite["tasks"] if task["kind"] == "author"}


@functools.cache
def card() -> str:
    """Read the one-page card G1 gives a model under `card`.

    Returns:
        The card's text, exactly as its bytes say.
    """
    return CARD.read_bytes().decode("utf-8")


def wyrd() -> str:
    """Name the `wyrd` to judge with.

    Returns:
        `WYRD` if it is set, else `wyrd` (from PATH).
    """
    return os.environ.get("WYRD") or "wyrd"


def judge(asked: dict[str, Any]) -> dict[str, Any]:
    """Ask judge.wy one thing (see its head).

    It runs in a directory of its own, which holds `asked.json` and nothing else, and is
    granted only that directory, to read.

    Args:
        asked: The request: `start`, `answer`, or `grade`, with what each takes.

    Returns:
        The judge's answer.

    Raises:
        RuntimeError: If the judge gave no answer, or refused the request.
    """
    with tempfile.TemporaryDirectory(prefix="wyrdbench-") as place:
        Path(place, "asked.json").write_bytes(json.dumps(asked).encode("utf-8"))
        ran = subprocess.run(
            [wyrd(), "run", str(JUDGE), "--grant", "fs.read=.", "--no-ledger", "--json"],
            cwd=place, capture_output=True, timeout=120, check=False)
    try:
        report = json.loads(ran.stdout.decode("utf-8"))
        answer: dict[str, Any] = json.loads(report["value"]["value"])
    except (ValueError, KeyError, TypeError):
        said = (ran.stdout + ran.stderr).decode("utf-8", "replace")[-400:]
        raise RuntimeError(f"the judge did not answer: {said}") from None
    if "error" in answer:
        raise RuntimeError(f"the judge refused: {answer['error']}")
    return answer


# --- A trial ---------------------------------------------------------------------------


def worst_case(prices: tuple[float, float], messages: list[dict[str, str]]) -> float:
    """Bound what the next request could cost, as G1's `worst_case` does.

    Args:
        prices: Dollars per million tokens, input and output.
        messages: The conversation the request would send.

    Returns:
        Its prompt at a generous three characters a token, and the whole output allowance,
        in dollars.
    """
    prompt = sum(len(message["content"]) for message in messages)
    return ((prompt // 3 + 100) * prices[0] + MAX_TOKENS * prices[1]) / 1e6


def run_trial(row: str, task: dict[str, Any], condition: str, ask: Ask, spent: float = 0.0,
              judge: Callable[[dict[str, Any]], dict[str, Any]] = judge) -> dict[str, Any]:
    """Hold one task under one condition as G1's `run_trial` holds it.

    Args:
        row: The model's row in MODELS.
        task: The task, from WyrdBench's suite.
        condition: `cold`, or `card`.
        ask: Asks the model a conversation, giving back its reply and that reply's usage.
        spent: What the run has spent on this model already, in dollars.
        judge: Judges as judge.wy does.

    Returns:
        The trial: how it ended (`converged`, `exhausted`, `stopped`, `not_run`, or
        `error`), in which round it converged, what its requests used and cost, the first
        thing still wrong at the end, and the last program the model wrote.
    """
    entry = MODELS[row]
    started = judge({"what": "start", "task": task, "condition": condition, "card": card()})
    messages = [{"role": "system", "content": started["system"]},
                {"role": "user", "content": started["prompt"]}]
    trial: dict[str, Any] = {
        "task": task["name"], "condition": condition,
        "model": f"{entry['provider']}:{entry['model']}",
        "status": "exhausted", "rounds": 0, "attempts": 0, "requests": 0,
        "input_tokens": 0, "output_tokens": 0, "cost_usd": 0.0, "truncated": 0,
        "stop": "", "note": "", "program": "",
    }
    while trial["attempts"] < ROUNDS:
        # Never start a request that could take this model's spending past its budget.
        worst = worst_case(entry["prices"], messages)
        if entry["budget"] and spent + trial["cost_usd"] + worst > entry["budget"]:
            trial["status"] = "not_run" if trial["attempts"] == 0 else "stopped"
            trial["stop"] = "budget"
            trial["note"] = "the next request could have passed the budget"
            break
        trial["attempts"] += 1
        try:
            reply, usage = ask(messages)
        except Exception as error:  # the trial ends where the model could not be reached
            trial["status"] = "error"
            trial["note"] = f"{type(error).__name__}: {error}"
            break
        trial["requests"] += 1
        trial["input_tokens"] += usage["input"]
        trial["output_tokens"] += usage["output"]
        trial["cost_usd"] += (usage["input"] * entry["prices"][0]
                              + usage["output"] * entry["prices"][1]) / 1e6
        if usage["cut_off"]:
            trial["truncated"] += 1
        messages.append({"role": "assistant", "content": reply})
        judged = judge({"what": "answer", "task": task, "reply": reply,
                        "cut_off": usage["cut_off"]})
        if judged["found"]:
            trial["program"] = judged["program"]
        if not judged["feedback"]:
            trial["status"] = "converged"
            trial["rounds"] = trial["attempts"]
            break
        trial["note"] = judged["feedback"][0]
        messages.append({"role": "user", "content": judged["follow_up"]})
    trial["cost_usd"] = round(trial["cost_usd"], 6)
    return trial


# --- Asking a model through gatecheck --------------------------------------------------


class Meter:
    """What each model response says it used.

    It reads each response as it arrives through gatecheck's shared client: live, or
    answered from a recording, which carries the same bytes.
    """

    def __init__(self) -> None:
        #: The usage of the last model response, or None.
        self.last: Usage | None = None

    def __call__(self, response: httpx.Response) -> None:
        """Read a response's usage, if it is a model's answer.

        Args:
            response: The response, as httpx hands it to an event hook.
        """
        if response.request.method != "POST":
            return
        try:
            response.read()
            body = response.json()
        except Exception:  # not a model's answer: nothing to read
            return
        if isinstance(body, dict):
            found = usage_of(str(response.request.url), body)
            if found is not None:
                self.last = found


def usage_of(url: str, body: dict[str, Any]) -> Usage | None:
    """Read a model response's usage.

    Output counts everything billed as output, Gemini's thinking included.

    Args:
        url: Where the request went.
        body: The response's JSON.

    Returns:
        Tokens in and out and whether the reply was cut off, or None for a body that is not
        a model's answer.
    """
    if url.endswith("/messages") and isinstance(body.get("usage"), dict):
        usage = body["usage"]
        given = sum(int(usage.get(key) or 0) for key in
                    ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"))
        return {"input": given, "output": int(usage.get("output_tokens") or 0),
                "cut_off": body.get("stop_reason") == "max_tokens"}
    if ":generateContent" in url and isinstance(body.get("usageMetadata"), dict):
        usage = body["usageMetadata"]
        candidates = body.get("candidates") or [{}]
        return {"input": int(usage.get("promptTokenCount") or 0),
                "output": int(usage.get("candidatesTokenCount") or 0)
                + int(usage.get("thoughtsTokenCount") or 0),
                "cut_off": candidates[0].get("finishReason") == "MAX_TOKENS"}
    if url.endswith("/chat/completions") and isinstance(body.get("usage"), dict):
        usage = body["usage"]
        choices = body.get("choices") or [{}]
        # Completion tokens include the reasoning tokens, which are billed as output.
        return {"input": int(usage.get("prompt_tokens") or 0),
                "output": int(usage.get("completion_tokens") or 0),
                "cut_off": choices[0].get("finish_reason") == "length"}
    if url.endswith("/api/chat") and "eval_count" in body:
        return {"input": int(body.get("prompt_eval_count") or 0),
                "output": int(body.get("eval_count") or 0),
                "cut_off": body.get("done_reason") == "length"}
    return None


METER = Meter()
#: What this run has spent on each row, in dollars.
SPENT: dict[str, float] = {}


@functools.cache
def metered() -> None:
    """Send every provider's requests through one client the meter reads, once a run."""
    import gatecheck
    import httpx

    gatecheck.set_client(httpx.Client(event_hooks={"response": [METER]}))


@functools.cache
def provider(row: str) -> Provider:
    """Make the row's gatecheck provider, with G1's patience, sending through the meter.

    Args:
        row: The model's row in MODELS.

    Returns:
        The provider.
    """
    from gatecheck.providers.anthropic import AnthropicProvider
    from gatecheck.providers.gemini import GeminiProvider
    from gatecheck.providers.ollama import OllamaProvider

    metered()
    kind = MODELS[row]["provider"]
    if kind == "anthropic":
        return AnthropicProvider(timeout=TIMEOUT_S)
    if kind == "gemini":
        return GeminiProvider(timeout=TIMEOUT_S)
    if kind == "openai":
        return reasoning_openai()
    return OllamaProvider(timeout=TIMEOUT_S)


def reasoning_openai() -> Provider:
    """Make gatecheck's OpenAI adapter send the output limit OpenAI's current models take.

    They refuse `max_tokens` and take `max_completion_tokens`, which the adapter does not
    send yet (gatecheck at 2800edab). The request goes through gatecheck's own HTTP layer,
    so it is retried, recorded and metered as every other provider's is; only the body's
    options differ: each one given is sent as it is.

    Returns:
        The provider.
    """
    import time

    from gatecheck import recording
    from gatecheck.providers._http import post_with_retries
    from gatecheck.providers.openai import OpenAIProvider
    from gatecheck.types import Completion

    class ReasoningOpenAI(OpenAIProvider):
        """gatecheck's OpenAI adapter, with every option sent as given."""

        def complete(self, model: str, messages: list[dict[str, str]],
                     options: dict[str, Any] | None = None) -> Completion:
            """Send messages to an OpenAI model, its options in the body as they are.

            Args:
                model: The model's id, such as `gpt-6.2-sol`.
                messages: Chat messages, each with a `role` and `content`.
                options: Body fields to send, such as `max_completion_tokens`.

            Returns:
                The response; an empty reply as empty text.

            Raises:
                RuntimeError: If OPENAI_API_KEY is not set (and no replay is running).
            """
            api_key = self.api_key or recording.placeholder_key()
            if not api_key:
                raise RuntimeError("OPENAI_API_KEY is not set")
            started = time.time()
            resp = post_with_retries(
                f"{self.base_url}/chat/completions",
                headers={"Authorization": f"Bearer {api_key}"},
                json={"model": model, "messages": messages, **(options or {})},
                timeout=self.timeout,
                max_retries=self.max_retries,
            )
            data = resp.json()
            choices = data.get("choices") or []
            text = (choices[0].get("message", {}).get("content") or "") if choices else ""
            usage = data.get("usage", {})
            return Completion(text=text, model=model, provider=self.name,
                              prompt_tokens=usage.get("prompt_tokens", 0),
                              completion_tokens=usage.get("completion_tokens", 0),
                              latency_s=round(time.time() - started, 3))

    return ReasoningOpenAI(timeout=TIMEOUT_S)


def target(row: str, given: dict[str, str]) -> Completion:
    """Run a trial as gatecheck's target for one row.

    Args:
        row: The model's row in MODELS.
        given: The task's input: `{"task": <name>, "condition": "cold" | "card"}`.

    Returns:
        A Completion whose text is the trial in JSON, with the tokens and the cost its
        requests reported.
    """
    from gatecheck.types import Completion

    entry = MODELS[row]
    model = provider(row)

    def ask(messages: list[dict[str, str]]) -> tuple[str, Usage]:
        METER.last = None
        answer = model.complete(entry["model"], messages, dict(entry["options"]))
        usage = METER.last or Usage(input=answer.prompt_tokens,
                                    output=answer.completion_tokens, cut_off=False)
        return answer.text, usage

    trial = run_trial(row, tasks()[given["task"]], given["condition"], ask,
                      SPENT.get(row, 0.0))
    SPENT[row] = SPENT.get(row, 0.0) + trial["cost_usd"]
    return Completion(text=json.dumps(trial, ensure_ascii=False),
                      model=f"{entry['provider']}:{entry['model']}", provider="python",
                      prompt_tokens=trial["input_tokens"],
                      completion_tokens=trial["output_tokens"], cost_usd=trial["cost_usd"])
