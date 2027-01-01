"""Helpers for building v2 ActionOutcome JSON payloads."""

from __future__ import annotations

from typing import Any


def view(title: str, pages: list[dict[str, Any]]) -> dict[str, Any]:
    return {"kind": "view", "title": title, "pages": pages}


def select(
    title: str,
    items: list[dict[str, Any]],
    continuation_token: str,
    *,
    subtitle: str | None = None,
    searchable: bool | None = None,
) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "kind": "select",
        "title": title,
        "items": items,
        "continuationToken": continuation_token,
    }
    if subtitle is not None:
        payload["subtitle"] = subtitle
    if searchable is not None:
        payload["searchable"] = searchable
    return payload


def confirm(title: str, message: str, continuation_token: str) -> dict[str, Any]:
    return {
        "kind": "confirm",
        "title": title,
        "message": message,
        "continuationToken": continuation_token,
    }


def form(
    title: str,
    fields: list[dict[str, Any]],
    continuation_token: str,
    *,
    submit_label: str | None = None,
) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "kind": "form",
        "title": title,
        "fields": fields,
        "continuationToken": continuation_token,
    }
    if submit_label is not None:
        payload["submitLabel"] = submit_label
    return payload


def notify(message: str, *, level: str = "info") -> dict[str, Any]:
    return {"kind": "notify", "level": level, "message": message}
