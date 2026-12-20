// quint test specs/search.qnt --match='^navigationTest$' --seed=1 --out-itf=specs/search.itf.json
module search {
  var command: { kind: str, value: str, index: int }
  // Page and position are one-based. Zero means there is no match.
  var observation: { count: int, position: int, page: int }
  var pages: List[int]

  pure def observe(results, i) = {
    count: results.length(),
    position: i,
    page: if (i == 0) 0 else results[i - 1],
  }

  action query(text, results) = all {
    command' = { kind: "query", value: text, index: 0 },
    pages' = results,
    observation' = observe(results, if (results.length() == 0) 0 else 1),
  }

  action click(i) = all {
    command' = { kind: "click", value: "", index: i },
    pages' = pages,
    observation' = if (i < pages.length()) observe(pages, i + 1) else observation,
  }

  action moveBy(delta) = {
    val i = observation.position + delta
    val n = pages.length()
    val position = if (n == 0) 0 else if (i > n) 1 else if (i < 1) n else i
    all {
      command' = { kind: "move", value: if (delta == 1) "next" else "previous", index: 0 },
      pages' = pages,
      observation' = observe(pages, position),
    }
  }

  run navigationTest = query("  ", [])
    .then(moveBy(1)).then(moveBy(-1))
    .then(click(0)).then(query(" PDF ", [1, 1, 3]))
    .then(click(2)).then(click(3)).then(click(0))
    .then(moveBy(-1)).then(moveBy(1))
    .then(moveBy(1)).then(moveBy(1))
    .then(query("契約", [1, 3])).then(click(2))
    .then(moveBy(1)).then(moveBy(-1))
    .then(query("請求", [3]))
    .then(moveBy(1)).then(moveBy(-1))
    .then(query("missing", []))
    .then(moveBy(-1)).then(moveBy(1))
}
