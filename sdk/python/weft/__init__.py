"""Weft for Python: brokered, journaled, replayable calls, at call granularity.

A ``Session`` gives a Python process what a Wyrd run is given by its operator:
capabilities minted from grants, a broker that holds every call to them, and a journal of
every call — so a run can be recorded, checked, and replayed offline. It works by running
``wyrd session`` beside the process and speaking ``wyrd.session.v0`` to it over JSON
lines.

What it guarantees is coarser than Wyrd, and it says so (design §5.2, §15.4): each call
made *through the session* is brokered, journaled, and answered from the record on
replay; the Python between calls is the process's own, and Weft sees none of it. A
session's ``ceiling`` holds that statement row by row, and every journal it records
carries it.

    import weft

    with weft.Session(grants=["fs.read=issues"], record="triage.wyj") as session:
        @session.tool
        def label(text):
            return "bug" if "crash" in text else "question"

        for name in session.list("issues"):
            print(name, label(session.read(f"issues/{name}")))

Run it again with ``weft.Session(replay="triage.wyj")`` in place of the grants and the
recording: every call is answered from the journal, ``label`` is not run, and nothing is
read from disk.
"""

import functools
import json
import os
import subprocess
import sys
from importlib import metadata

__all__ = ["Session", "Response", "Evidence", "WeftError", "Failed", "Denied", "Stopped", "SDK"]

__version__ = "0.1.0"

#: How this SDK names itself in the journals it records.
SDK = f"weft-python {__version__}"

# The name this SDK is installed under, whose wheel for a platform carries `wyrd`.
_DISTRIBUTION = "wyrd-weft"


class WeftError(Exception):
    """The session could not start, or its process answered something unexpected."""


class Failed(WeftError):
    """The world answered a call with a failure — no such file, a refused connection — or a
    tool failed. The process may handle it; the session goes on."""


class Denied(BaseException):
    """The broker refused a call: it reaches past what the session was granted. The
    session has ended. It is not an ``Exception``, so ``except Exception`` does not swallow
    it: reaching past a grant is outside what the process was granted for."""

    def __init__(self, message, grant=None):
        super().__init__(message if grant is None else f"{message} (grant it: {grant})")
        self.message = message
        #: The flag that would allow the call, where one would.
        self.grant = grant


class Stopped(BaseException):
    """The session has stopped: after a denial, or because a replay parted from its record.
    Like ``Denied``, it is not an ``Exception``."""


class Response:
    """An HTTP response, as the session answered it."""

    def __init__(self, status, headers, body):
        self.status = status
        #: Header names and values, in order.
        self.headers = [tuple(pair) for pair in headers]
        self.body = body

    def header(self, name):
        """The first value of a header, by name in any case, or ``None``."""
        for key, value in self.headers:
            if key.lower() == name.lower():
                return value
        return None

    def __repr__(self):
        return f"Response(status={self.status}, body={len(self.body)} chars)"


class Evidence:
    """A file cited as evidence, as the session's journal records it: its kind, its path as
    written, its size, and its BLAKE3 and SHA-256 hashes (lower-case hex), never its bytes.
    SHA-256 is there so that a tool with only the standard library can check it:
    ``hashlib.sha256(data).hexdigest() == evidence.sha256``."""

    def __init__(self, path, kind, size, blake3, sha256):
        self.path = path
        self.kind = kind
        self.size = size
        self.blake3 = blake3
        self.sha256 = sha256

    def __eq__(self, other):
        return isinstance(other, Evidence) and vars(self) == vars(other)

    def __repr__(self):
        return (f"Evidence(kind={self.kind!r}, path={self.path!r}, size={self.size}, "
                f"sha256={self.sha256[:16]}...)")


def _main_file():
    main = sys.modules.get("__main__")
    path = getattr(main, "__file__", None)
    return os.path.abspath(path) if path else None


def _bundled():
    """The ``wyrd`` this SDK's own wheel installed, or ``None``.

    A wheel built for a platform carries the binary, and pip puts it among the
    environment's scripts; the wheel's record says where. It counts only when this module
    is the one that wheel installed, so a checkout on ``sys.path`` never runs a binary some
    other install left behind.
    """
    try:
        files = metadata.distribution(_DISTRIBUTION).files or []
    except metadata.PackageNotFoundError:
        return None
    here = os.path.realpath(__file__)
    own, binary = False, None
    for file in files:
        located = os.path.realpath(file.locate())
        if located == here:
            own = True
        elif file.name in ("wyrd", "wyrd.exe") and os.path.isfile(located):
            binary = located
    return binary if own else None


def _find_wyrd(given=None, environ=None, bundled=_bundled):
    """Which ``wyrd`` a session runs: the one given, then ``WYRD``, then the one this SDK's
    wheel installed, then ``wyrd`` on ``PATH``."""
    environ = os.environ if environ is None else environ
    return given or environ.get("WYRD") or bundled() or "wyrd"


class Session:
    """A session with Weft, live, recorded, or replayed. Use it as a context manager, or
    call ``close`` when the process is done with it.

    Live or recorded, the operator's authority is given here: ``grants`` (``net=<host>``,
    ``fs=<path>``, ``fs.read=<path>``, ``fs.write=<path>``), ``env`` (``NAME`` or
    ``NAME=VALUE``), ``credentials`` (``HEADER@HOST=ENV``, attached by the session and never
    handed to Python), ``principal``, and ``net_requests``. Replayed, all of it comes from
    the journal, and none may be given.

    ``record=`` names a journal: every call, hash-chained, replayable. ``ledger=`` names a T0
    ledger, beside a journal or alone: every call by the hash of what passed, never the
    payload, which answers ``wyrd why`` and does not replay.

    The ``wyrd`` it runs is ``wyrd=``, else the ``WYRD`` environment variable, else the one
    this SDK's wheel installed, else ``wyrd`` on ``PATH``. ``session.wyrd`` says which.
    """

    def __init__(self, *, grants=(), env=(), credentials=(), principal=None, record=None,
                 replay=None, net_requests=None, net_timeout=None, program=None, wyrd=None,
                 ledger=None):
        if replay and (grants or env or credentials or principal or record or net_requests
                       or ledger):
            raise WeftError("a replayed session runs under its journal's grants; give only replay=")
        #: The ``wyrd`` binary the session runs.
        self.wyrd = _find_wyrd(wyrd)
        program = program or _main_file()
        command = [self.wyrd, "session", "--sdk", SDK]
        if program:
            command += ["--program", program]
        if replay:
            command += ["--replay", os.fspath(replay)]
        else:
            for grant in grants:
                command += ["--grant", grant]
            for name in env:
                command += ["--env", name]
            for credential in credentials:
                command += ["--credential", credential]
            if principal:
                command += ["--as", principal]
            if net_requests is not None:
                command += ["--net-requests", str(net_requests)]
            if net_timeout is not None:
                command += ["--net-timeout", str(net_timeout)]
            if record:
                command += ["--record", os.fspath(record)]
            if ledger:
                command += ["--ledger", os.fspath(ledger)]
        try:
            self._process = subprocess.Popen(
                command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, encoding="utf-8", bufsize=1)
        except OSError as error:
            fix = ""
            if isinstance(error, FileNotFoundError):
                fix = (f" (install a {_DISTRIBUTION} wheel built for this platform, which carries"
                       " `wyrd`, or name one with WYRD or wyrd=)")
            raise WeftError(f"could not start `{self.wyrd} session`: {error}{fix}") from None
        self._next = 0
        self._closed = False
        #: What the session answered when it was closed: the journal's head, or whether a
        #: replay matched its record.
        self.summary = None
        greeting = self._read()
        if "refused" in greeting:
            self._end()
            raise WeftError(greeting["refused"])
        #: ``live``, ``record``, or ``replay``.
        self.mode = greeting["mode"]
        #: Who the session acts as.
        self.principal = greeting["principal"]
        #: What the session's journal vouches for, and how finely: each guarantee, and the
        #: granularity it holds at (§5.2). Coarser than a Wyrd run's, and said so.
        self.ceiling = {row["guarantee"]: row["granularity"] for row in greeting["ceiling"]}

    # --- Files -----------------------------------------------------------------------

    def read(self, path):
        """A file's text."""
        return self._call("fs.read", path=path)

    def write(self, path, text):
        """Write a file, replacing what it held."""
        self._call("fs.write", path=path, text=text)

    def list(self, path):
        """The names in a directory, sorted."""
        return self._call("fs.list", path=path)

    def exists(self, path):
        """Whether a file or directory is there."""
        return self._call("fs.exists", path=path)

    def cite(self, path, kind):
        """Cite a file another tool made as evidence, such as a Kinescope bundle
        (``kinescope.bundle``) or a gatecheck report (``gatecheck.report``), and return its
        ``Evidence``. It is read as ``read`` reads, under the same grants, and refused where a
        read would be. The journal keeps its kind, its path as written, its size, and its
        BLAKE3 and SHA-256 hashes, never its bytes; on replay the record answers and nothing
        is read. ``wyrd journal verify <journal> --evidence <dir>`` hashes it again later.
        A kind is a name of letters, digits, ``.``, ``-``, and ``_``."""
        held = self._call("cite", path=os.fspath(path), kind=kind)
        return Evidence(os.fspath(path), kind, held["size"], held["blake3"], held["sha256"])

    # --- The network -----------------------------------------------------------------

    def get(self, url, headers=None):
        """An HTTP GET. A redirect is answered as it came: requesting where it points is
        another call, authorized like one."""
        return Response(**self._call("net.get", url=url, headers=dict(headers or {})))

    def post(self, url, body, headers=None):
        """An HTTP POST of ``body``, which is text."""
        return Response(**self._call("net.post", url=url, body=body, headers=dict(headers or {})))

    # --- Ambient: the environment and the clock --------------------------------------

    def env(self, name):
        """An environment variable the operator let the session see, or ``None``."""
        return self._call("env.get", name=name)

    def now(self):
        """The real time, in milliseconds since the Unix epoch — the recorded time, on replay."""
        return self._call("clock.now")

    def sleep(self, ms):
        """Wait ``ms`` milliseconds; on replay, not again."""
        self._call("clock.sleep", ms=int(ms))

    # --- The process's own tools ------------------------------------------------------

    def tool(self, function=None, *, name=None):
        """Journal a function's calls: ``@session.tool``. Live, each call runs the function;
        replayed, the journal answers and the function is not run. Arguments and results are
        JSON values. What the function does inside is the process's own, which Weft does not
        see — so a tool that reads a file itself is not brokered; read it through the session.
        """
        def wrap(fn):
            tool_name = name or fn.__qualname__

            @functools.wraps(fn)
            def call(*args, **kwargs):
                arguments = {"args": list(args), "kwargs": kwargs}
                return self.call_tool(tool_name, arguments, lambda: fn(*args, **kwargs))

            return call

        return wrap(function) if function is not None else wrap

    def call_tool(self, name, arguments, run):
        """Call the tool ``name`` with ``arguments`` (a JSON value) through the session:
        ``run`` runs it, if the session asks — live, but never on replay."""
        try:
            text = json.dumps(arguments, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        except (TypeError, ValueError) as error:
            raise WeftError(f"the arguments of the tool `{name}` are not JSON values: {error}") from None
        self._next += 1
        call = self._next
        self._send({"id": call, "op": "tool", "name": name, "args": text})
        answer = self._read()
        if answer.get("run"):
            try:
                result = json.dumps(run(), sort_keys=True, separators=(",", ":"), ensure_ascii=False)
                self._send({"id": call, "op": "tool.result", "ok": result})
            except Exception as error:  # the tool's failure is recorded and raised as Failed
                self._send({"id": call, "op": "tool.result", "err": f"{type(error).__name__}: {error}"})
            answer = self._read()
        return json.loads(self._unwrap(answer))

    # --- Ending ------------------------------------------------------------------------

    def close(self, status="ok", value=None, error=None):
        """End the session, and return its summary: the journal it recorded and its head,
        or whether a replay matched its record."""
        if self._closed:
            return self.summary
        self._closed = True
        self._next += 1
        request = {"id": self._next, "op": "close", "status": status}
        if value is not None:
            request["value"] = str(value)
        if error is not None:
            request["error"] = str(error)
        self._send(request)
        answer = self._read()
        self._end()
        self.summary = answer.get("ok", answer)
        return self.summary

    def __enter__(self):
        return self

    def __exit__(self, kind, error, _traceback):
        if kind is None:
            self.close()
        else:
            self.close("error", error=f"{kind.__name__}: {error}")
        return False

    # --- The wire ----------------------------------------------------------------------

    def _call(self, op, **fields):
        self._next += 1
        self._send({"id": self._next, "op": op, **fields})
        return self._unwrap(self._read())

    @staticmethod
    def _unwrap(answer):
        if "ok" in answer:
            return answer["ok"]
        if "err" in answer:
            raise Failed(answer["err"])
        if "denied" in answer:
            raise Denied(answer["denied"]["message"], answer["denied"].get("grant"))
        if "stopped" in answer:
            raise Stopped(answer["stopped"])
        if "invalid" in answer:
            raise WeftError(f"the session did not take a request: {answer['invalid']}")
        raise WeftError(f"an answer this SDK does not read: {answer}")

    def _send(self, request):
        try:
            self._process.stdin.write(json.dumps(request, ensure_ascii=False) + "\n")
            self._process.stdin.flush()
        except OSError:
            raise WeftError(f"the session has ended: {self._stderr()}") from None

    def _read(self):
        line = self._process.stdout.readline()
        if not line:
            raise WeftError(f"the session has ended: {self._stderr()}")
        return json.loads(line)

    def _end(self):
        """Let the session's process finish, close every pipe to it, and return what it
        said on its error stream."""
        try:
            _, said = self._process.communicate(timeout=10)
            return (said or "").strip()
        except subprocess.TimeoutExpired:
            self._process.kill()
            self._process.communicate()
            return ""
        except (OSError, ValueError):
            return ""

    def _stderr(self):
        return self._end() or "it did not say why"
