module sdk {
  var command: {op: str}
  var observation: {accepted: bool, jobs: int, pages: int}

  action invoke(op, accepted, jobs, pages) = all {
    command' = {op: op},
    observation' = {accepted: accepted, jobs: jobs, pages: pages},
  }
  run sdkTest = invoke("escape", false, 0, 0)
    .then(invoke("absolute", false, 0, 0))
    .then(invoke("link", false, 0, 0))
    .then(invoke("linkedDir", false, 0, 0))
    .then(invoke("hardlink", false, 0, 0))
    .then(invoke("invalidId", false, 0, 0))
    .then(invoke("broken", false, 0, 0))
    .then(invoke("inspect", true, 1, 2))
    .then(invoke("restart", true, 1, 2))
    .then(invoke("conflict", false, 1, 0))
    .then(invoke("changed", false, 1, 0))
    .then(invoke("concurrent", true, 2, 2))
}
