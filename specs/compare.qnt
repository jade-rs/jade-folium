module compare {
  // One-based page numbers. Zero marks an absent side of a change.
  var command: { before: str, after: str }
  var observation: { oldPages: List[int], newPages: List[int], removed: List[str], added: List[str] }

  action check(left, right, oldPages, newPages, removed, added) = all {
    command' = {before: left, after: right},
    observation' = {oldPages: oldPages, newPages: newPages, removed: removed, added: added},
  }

  run compareTest = check("base", "copy", [], [], [], [])
    .then(check("base", "insert", [0], [2], [], ["Notice"]))
    .then(check("insert", "base", [2], [0], ["Notice"], []))
    .then(check("base", "update", [2], [2], ["100"], ["150"]))
    .then(check("base", "mixed", [0, 2, 4], [2, 3, 0], ["100", "End"], ["Notice", "150"]))
    .then(check("base", "image", [3], [3], [], []))
    .then(check("base", "stamp", [1], [1], [], []))
    .then(check("forms", "revised", [0, 2], [2, 3], ["100"], ["Invoice", "ID-4", "100", "150"]))
    .then(check("revised", "forms", [2, 3], [0, 2], ["Invoice", "ID-4", "100", "150"], ["100"]))
}
