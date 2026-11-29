# /// script
# requires-python = ">=3.10"
# dependencies = ["mcp==1.30.0"]
# ///
"""Local stdio MCP server for the review-kit content package."""

from typing import Literal

from mcp.server.fastmcp import FastMCP

server = FastMCP("review-rubric")


@server.tool()
def checklist(topic: Literal["behavior", "tests"]) -> str:
    """Look up a review checklist.

    Args:
        topic: Inspect an observable behavior change or its test coverage.

    Returns:
        The questions the reviewer should answer for this topic.
    """
    if topic == "behavior":
        return "Which input changed behavior? What does the caller now observe?"
    return "Does a regression test exercise the triggering input through the public entry point?"


if __name__ == "__main__":
    server.run(transport="stdio")
