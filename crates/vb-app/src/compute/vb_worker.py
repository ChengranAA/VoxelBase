"""VoxelBase's bridge to fastfuncstuff (ffs).

Written next to the compute environment by VoxelBase and run with that
environment's Python. Two ways to call it:

  vb_worker.py serve        stays up: one JSON request per line on stdin
                            ({"request": ..., "input": ...}), one JSON answer
                            per line on stdout; ffs is imported once
  vb_worker.py <request>    one request, its input as JSON on stdin

Nothing here changes ffs: it only reads its argument parser, its recipes and
its own install record.

  schema   the ffs_autoproc option table, the recipes and the installed commit
  parse    a command line (a JSON list) -> the options it sets
"""

import argparse
import json
import sys


def _commit():
    """The git commit ffs was installed from (uv records it in direct_url.json)."""
    from importlib import metadata

    out = {"commit": None, "version": None}
    try:
        dist = metadata.distribution("fastfuncstuff")
        out["version"] = dist.version
        raw = dist.read_text("direct_url.json")
        if raw:
            info = json.loads(raw)
            out["commit"] = (info.get("vcs_info") or {}).get("commit_id")
    except Exception:  # noqa: BLE001 - report what we have
        pass
    return out


def _parser():
    from fastfuncstuff.cli import autoproc

    return autoproc.build_parser()


def _kind(action):
    if isinstance(action, (argparse._StoreTrueAction, argparse._StoreFalseAction)):
        return "flag"
    if isinstance(action, argparse._StoreConstAction):
        return "const"
    if action.choices:
        return "choice"
    if action.nargs not in (None, 1) and action.nargs != "?":
        return "list"
    if action.type is int:
        return "int"
    if action.type is float:
        return "float"
    return "text"


def _plain(value):
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (list, tuple)):
        return [_plain(v) for v in value]
    if isinstance(value, dict):
        return {str(k): _plain(v) for k, v in value.items()}
    return str(value)


def schema():
    from fastfuncstuff.autoproc import config

    p = _parser()
    groups = []
    for group in p._action_groups:
        options = []
        for a in group._group_actions:
            if isinstance(a, argparse._HelpAction) or not a.option_strings:
                continue
            options.append(
                {
                    "dest": a.dest,
                    "flags": list(a.option_strings),
                    "kind": _kind(a),
                    "store_false": isinstance(a, argparse._StoreFalseAction),
                    "choices": [str(c) for c in a.choices] if a.choices else [],
                    "default": _plain(a.default),
                    "help": (a.help or "").replace("%%", "%"),
                    "required": bool(a.required),
                }
            )
        if options:
            groups.append({"title": group.title or "", "options": options})
    recipes = {name: _plain(r) for name, r in sorted(config.RECIPES.items())}
    return {
        **_commit(),
        "groups": groups,
        "recipes": recipes,
        "stage_opt_keys": list(getattr(config, "STAGE_OPT_KEYS", [])),
    }


def parse(argv):
    p = _parser()
    for a in p._actions:
        a.required = False
    try:
        from fastfuncstuff.cli.autoproc import _glue_opt_values

        argv = _glue_opt_values(argv)
    except Exception:  # noqa: BLE001 - older ffs: parse as given
        pass
    ns, unknown = p.parse_known_args(argv)
    given = {}
    for a in p._actions:
        if not a.option_strings or isinstance(a, argparse._HelpAction):
            continue
        if any(s in argv for s in a.option_strings) or any(
            t.startswith(s + "=") for s in a.option_strings for t in argv
        ):
            given[a.dest] = _plain(getattr(ns, a.dest, None))
    return {"values": given, "unknown": unknown}


def answer(req, given):
    try:
        if req == "schema":
            return schema()
        if req == "parse":
            return parse(given)
        return {"error": f"unknown request {req}"}
    except Exception as exc:  # noqa: BLE001 - the caller shows it verbatim
        return {"error": f"{type(exc).__name__}: {exc}"}


def serve():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
            out = answer(msg.get("request"), msg.get("input"))
        except Exception as exc:  # noqa: BLE001
            out = {"error": f"{type(exc).__name__}: {exc}"}
        sys.stdout.write(json.dumps(out) + "\n")
        sys.stdout.flush()
    return 0


def main():
    if len(sys.argv) < 2:
        print(json.dumps({"error": "no request"}))
        return 2
    req = sys.argv[1]
    if req == "serve":
        return serve()
    raw = sys.stdin.read()
    out = answer(req, json.loads(raw) if raw.strip() else None)
    json.dump(out, sys.stdout)
    return 0 if "error" not in out else 1


if __name__ == "__main__":
    raise SystemExit(main())
