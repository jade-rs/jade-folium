module batch {
  var command: {kind: str}
  var observation: {nextFile: int, statuses: List[str]}

  action start = all {
    command' = {kind: "start"},
    observation' = {nextFile: 1, statuses: ["pending", "pending", "pending"]},
  }

  action finish(status) = {
    val i = observation.nextFile
    all {
      command' = {kind: status},
      observation' = if (i == 0) observation else {
        nextFile: if (i == observation.statuses.length()) 0 else i + 1,
        statuses: observation.statuses.replaceAt(i - 1, status),
      },
    }
  }

  action pause = all {
    command' = {kind: "pause"},
    observation' = observation,
  }

  action restart = all {
    command' = {kind: "restart"},
    observation' = observation,
  }

  run batchTest = start.then(restart).then(finish("inspected")).then(pause).then(restart)
    .expect(observation.nextFile == 2)
    .then(finish("failed")).then(pause).then(restart)
    .expect(observation.nextFile == 3)
    .then(finish("inspected")).then(pause).then(finish("failed"))
    .expect(observation.nextFile == 0 and observation.statuses == ["inspected", "failed", "inspected"])
}
