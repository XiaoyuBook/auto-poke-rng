"""JSONL host for the self-contained FRLG planner snapshot.

The planner and the data it needs live under this application's runtime tree.
An explicit ``FRLG_AUTO_RNG_ROOT`` override is retained for development and
contract comparison, but a normal checkout or packaged build never needs a
second project directory.
"""
from __future__ import annotations

from dataclasses import fields, is_dataclass
from enum import Enum
import json
import os
from pathlib import Path
import sys


def _source_root() -> Path:
    configured = os.environ.get("FRLG_AUTO_RNG_ROOT")
    if configured:
        return Path(configured).resolve()
    return Path(__file__).resolve().parent / "frlg_planner"


SOURCE_ROOT = _source_root()
if not SOURCE_ROOT.is_dir():
    raise RuntimeError(f"找不到内置 FRLG planner 运行时目录：{SOURCE_ROOT}")
sys.path.insert(0, str(SOURCE_ROOT))

from automation.planner import AutoSearchRequest, search_best_plan  # noqa: E402

_last_plan = None


def _native_plan(value):
    """Temporary project-generator adapter, not a planner fallback.

    Electron supplies the retained C++ result; no search is repeated in Python.
    Remove this boundary when the project generator is migrated.
    """
    from automation.planner import RunPlan
    from automation.support import RouteSupport, RouteSupportLevel
    from rng.tenlines_utils import GameSettings, InitialSeedResult, IVs, SearcherResult
    request = _request(value['request'])
    request.validate()
    target = SearcherResult(**{**value['target'], 'ivs': IVs(**value['target']['ivs'])})
    initial = InitialSeedResult(**{**value['initial_seed'], 'settings': GameSettings(**value['initial_seed']['settings'])})
    support = RouteSupport(**{**value['route_support'], 'level': RouteSupportLevel(value['route_support']['level'])})
    return RunPlan(request, target, initial, value['selection']['iv_total'], support, tuple(value['warnings']))


def _serialize(value):
    if isinstance(value, Enum):
        return value.value
    if is_dataclass(value):
        return {field.name: _serialize(getattr(value, field.name)) for field in fields(value)}
    if isinstance(value, dict):
        return {str(key): _serialize(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [_serialize(item) for item in value]
    if isinstance(value, Path):
        return str(value)
    return value


def _request(payload: dict) -> AutoSearchRequest:
    return AutoSearchRequest(**payload)


def _dispatch(method: str, payload: dict):
    global _last_plan
    if method == 'prepare':
        from frlg_execution import prepare
        if 'nativePlan' in payload:
            _last_plan = _native_plan(payload['nativePlan'])
        if _last_plan is None or payload.get('request') != _serialize(_last_plan.to_dict()['request']):
            raise ValueError('方案已失效，请重新搜索')
        return prepare(_last_plan, payload)
    if method == 'finalize':
        from frlg_execution import finalize
        return finalize(payload)
    request = _request(payload)
    if method == "validate":
        request.validate()
        return {"valid": True, "source": str(SOURCE_ROOT)}
    if method == "search":
        _last_plan = None
        result = search_best_plan(request)
        _last_plan = result.plan
        return _serialize(result.to_dict())
    raise ValueError(f"未知 FRLG RNG 方法：{method}")


def main() -> int:
    for line in sys.stdin:
        message = None
        try:
            message = json.loads(line)
            if message.get("command") == "shutdown":
                return 0
            identifier = message.get("id")
            result = _dispatch(str(message.get("method", "")), message.get("params") or {})
            print(json.dumps({"id": identifier, "ok": True, "result": result}, ensure_ascii=False), flush=True)
        except Exception as error:  # noqa: BLE001 - the JSONL boundary must remain alive
            print(json.dumps({"id": message.get("id") if isinstance(message, dict) else None, "ok": False,
                              "error": {"message": str(error)}}, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
