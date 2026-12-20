module cli {
  var command: {op: str}
  var observation: {code: int, rows: int, pages: int, failures: int}

  action invoke(op, code, rows, pages, failures) = all {
    command' = {op: op},
    observation' = {code: code, rows: rows, pages: pages, failures: failures},
  }

  run cliTest = invoke("inspect", 0, 2, 5, 0)
    .then(invoke("mixed", 1, 3, 5, 1))
    .then(invoke("compare", 0, 2, 0, 0))
    .then(invoke("invalid", 2, 0, 0, 0))
}
