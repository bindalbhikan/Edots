"""Read-only SQL over the agent's own tables: one SELECT, only the named tables, no file or URL ever.

    select(query, **tables) -> polars.DataFrame     raises QueryRefused before anything runs

Polars SQL has table functions (read_csv, read_parquet, read_json, read_ndjson, read_ipc) that read any local path
or http(s) URL in a FROM clause. A model-written query (Telegram chat, app chat, the watcher reading portal text)
could read `.env`, a service account or `.git/config` with them. Polars offers no switch to turn them off, and
planning such a query already opens the file, so the query is checked here, before Polars sees it:

  * it is tokenised the way the SQL parser reads it (strings, quoted identifiers, comments); anything this
    tokeniser cannot read surely (a backslash in a string, `$`, `#`, an unterminated string) is refused;
  * one statement only, starting with SELECT or WITH;
  * every table a FROM / JOIN / comma names is one of the given tables or a WITH name, never a call `name(...)`,
    a string or anything else; a parenthesis there may only open a subquery or a nested join, checked the same way;
  * belt and braces: a call to any read_* / scan_* function is refused anywhere in the query.

Every refusal is fail closed: a query this check does not understand is refused, never run.
"""
from __future__ import annotations

import re
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import polars as pl

_WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
_NUMBER = re.compile(r"(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?")
_PUNCT = ("<>", "<=", ">=", "!=", "||", "::", "->>", "->", "(", ")", ",", ".", "*", "+", "-", "/", "%", "=", "<", ">",
          "[", "]", ":", ";", "&", "|", "^", "~", "!", "?", "{", "}")
# FROM inside these calls is part of the call (EXTRACT(YEAR FROM d), SUBSTRING(s FROM 1 FOR 2)), not a table
_FROM_CALLS = {"extract", "substring", "substr", "trim", "overlay", "position", "date_part"}
_SUBQUERY = {"select", "with", "values"}
_CLAUSE_END = {"where", "group", "having", "order", "limit", "offset", "union", "intersect", "except", "qualify",
               "window", "fetch", "select"}


class QueryRefused(ValueError):
    """The query is not one plain SELECT over the given tables; nothing was run."""


def _tokens(query: str) -> list[tuple[str, str]]:
    """(kind, text) pairs: kind is word, ident (quoted, text unquoted), string, number or punct."""
    out: list[tuple[str, str]] = []
    i, n = 0, len(query)
    while i < n:
        ch = query[i]
        if ch.isspace():
            i += 1
        elif query.startswith("--", i):
            end = query.find("\n", i)
            i = n if end < 0 else end + 1
        elif query.startswith("/*", i):
            end = query.find("*/", i + 2)
            if end < 0:
                raise QueryRefused("unterminated comment")
            i = end + 2
        elif ch == "'":
            j, text = i + 1, []
            while True:
                if j >= n:
                    raise QueryRefused("unterminated string")
                if query[j] == "\\":
                    raise QueryRefused("a backslash in a string is not allowed")
                if query[j] == "'":
                    if query.startswith("''", j):
                        text.append("'")
                        j += 2
                        continue
                    break
                text.append(query[j])
                j += 1
            out.append(("string", "".join(text)))
            i = j + 1
        elif ch in "\"`":
            j, text = i + 1, []
            while True:
                if j >= n:
                    raise QueryRefused("unterminated quoted name")
                if query[j] == ch:
                    if query.startswith(ch * 2, j):
                        text.append(ch)
                        j += 2
                        continue
                    break
                text.append(query[j])
                j += 1
            out.append(("ident", "".join(text)))
            i = j + 1
        elif m := _WORD.match(query, i):
            out.append(("word", m.group()))
            i = m.end()
        elif m := _NUMBER.match(query, i):
            out.append(("number", m.group()))
            i = m.end()
        else:
            p = next((p for p in _PUNCT if query.startswith(p, i)), None)
            if p is None:
                raise QueryRefused(f"character {ch!r} is not allowed")
            out.append(("punct", p))
            i += len(p)
    return out


def _is(tok: tuple[str, str] | None, *words: str) -> bool:
    return tok is not None and tok[0] == "word" and tok[1].lower() in words


def _name(tok: tuple[str, str] | None) -> str | None:
    return tok[1] if tok is not None and tok[0] in ("word", "ident") else None


def check(query: str, tables: set[str]) -> str:
    """The query with any one trailing `;` removed, or QueryRefused. `tables`: the names the query may read."""
    toks = _tokens(query)
    if toks and toks[-1] == ("punct", ";"):
        toks.pop()
    if not toks or not _is(toks[0], "select", "with"):
        raise QueryRefused("one SELECT query only")
    if ("punct", ";") in toks:
        raise QueryRefused("one SELECT query only")
    allowed = {t.lower() for t in tables}
    # WITH names: `name AS (` or `name (cols) AS (`
    for k, tok in enumerate(toks):
        if _is(tok, "as") and k + 1 < len(toks) and toks[k + 1] == ("punct", "("):
            j = k - 1
            if j >= 0 and toks[j] == ("punct", ")"):          # a column list: step back to its `(`
                depth = 0
                while j >= 0:
                    depth += toks[j] == ("punct", ")")
                    depth -= toks[j] == ("punct", "(")
                    if depth == 0:
                        break
                    j -= 1
                j -= 1
            if (name := _name(toks[j] if j >= 0 else None)) is not None:
                allowed.add(name.lower())
    # anywhere: no read_* / scan_* call (quoted or not, any case, comments already gone)
    for k, tok in enumerate(toks[:-1]):
        name = _name(tok)
        if name and toks[k + 1] == ("punct", "(") and re.match(r"(read|scan)_", name, re.I):
            raise QueryRefused(f"{name}() is not allowed: the query may read only {', '.join(sorted(tables))}")
    # every table position names an allowed table, a subquery or a nested join
    frames = [{"from": False, "call": None}]              # one per open parenthesis: in a FROM clause? opened by?
    expect = False                                          # the next token is a table position
    k = 0
    while k < len(toks):
        tok = toks[k]
        top = frames[-1]
        if expect:
            if tok == ("punct", "("):
                frames.append({"from": True, "call": None})
                k += 1
                continue                                    # still a table position: subquery or nested join
            if _is(tok, *_SUBQUERY):
                expect = False
                top["from"] = False
                k += 1
                continue
            name = _name(tok)
            if name is None:
                raise QueryRefused(f"{tok[1]!r} is not a table: the query may read only {', '.join(sorted(tables))}")
            parts = [name]
            while k + 2 < len(toks) and toks[k + 1] == ("punct", ".") and _name(toks[k + 2]) is not None:
                parts.append(toks[k + 2][1])
                k += 2
            if k + 1 < len(toks) and toks[k + 1] == ("punct", "("):
                raise QueryRefused(f"{'.'.join(parts)}() is not allowed in FROM: table functions read files")
            if len(parts) > 1 or parts[0].lower() not in allowed:
                raise QueryRefused(f"unknown table {'.'.join(parts)!r}: the query may read only "
                                   f"{', '.join(sorted(tables))}")
            expect = False
            k += 1
            continue
        if tok == ("punct", "("):
            prev = toks[k - 1] if k else None
            frames.append({"from": False, "call": (_name(prev) or "").lower() if _name(prev) else None})
        elif tok == ("punct", ")"):
            if len(frames) == 1:
                raise QueryRefused("unbalanced parentheses")
            frames.pop()
        elif _is(tok, "from"):
            if top["call"] not in _FROM_CALLS:
                top["from"] = True
                expect = True
        elif _is(tok, "join"):
            top["from"] = True
            expect = True
        elif tok == ("punct", ",") and top["from"]:
            expect = True
        elif _is(tok, *_CLAUSE_END):
            top["from"] = False
        k += 1
    if expect or len(frames) != 1:
        raise QueryRefused("the query is not complete")
    return query.strip().rstrip(";")


def select(query: str, **tables: pl.DataFrame) -> pl.DataFrame:
    """Run one checked SELECT over `tables` (name -> frame); QueryRefused before anything runs."""
    import polars as pl
    checked = check(query, set(tables))
    return pl.SQLContext(tables, eager=True).execute(checked)
