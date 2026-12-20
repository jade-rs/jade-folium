module runner {
  var command: {op: str}
  var observation: {code: int, rows: int, failures: int, jobs: int}
  action invoke(op, code, rows, failures, jobs) = all {
    command' = {op: op},
    observation' = {code: code, rows: rows, failures: failures, jobs: jobs},
  }
  run runnerTest = invoke("badRoots", 2, 0, 0, 0)
    .then(invoke("mixed", 1, 5, 3, 2))
    .then(invoke("restart", 0, 2, 0, 2))
    .then(invoke("collision", 1, 1, 1, 2))
    .then(invoke("recovery", 0, 1, 0, 3))
}
