module removal {
  // Two separate regions on different pages in the sample.
  var command: { kind: str, value: int }
  var observation: { accepted: bool, written: bool, original: bool }
  var removed: Set[int]

  action start = all {
    removed' = Set(),
    command' = {kind: "open", value: 0},
    observation' = {accepted: false, written: false, original: true},
  }

  action save(id) = {
    val valid = (id == 0 or id == 1) and removed == Set()
    all {
      removed' = if (valid) Set(id) else removed,
      command' = {kind: "save", value: id},
      observation' = {accepted: valid, written: valid or removed != Set(), original: true},
    }
  }

  action check(id) = all {
    removed' = removed,
    command' = {kind: "check", value: id},
    observation' = {accepted: removed.contains(id), written: removed != Set(), original: true},
  }

  run removalTest = start.then(check(0)).then(save(2)).then(save(0))
    .then(check(0)).then(check(1)).then(save(1)).then(check(1)).then(check(0))
    .expect(observation.accepted and observation.original)
}
