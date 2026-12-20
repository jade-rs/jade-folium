// quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
module review {
  var count: int
  var chosen: Set[int]
  var command: { kind: str, value: int }
  var observation: { enabled: bool, ids: List[int] }

  pure def observe(n, ids) = {
    enabled: ids != Set(),
    ids: range(0, n).select(i => ids.contains(i)),
  }

  action openFile(n) = all {
    count' = n,
    chosen' = Set(),
    command' = { kind: "open", value: n },
    observation' = observe(n, Set()),
  }

  action toggle(i) = {
    val updated = if (i >= count) chosen
      else if (chosen.contains(i)) chosen.exclude(Set(i))
      else chosen.union(Set(i))
    all {
      count' = count,
      chosen' = updated,
      command' = { kind: "toggle", value: i },
      observation' = observe(count, updated),
    }
  }

  run selectionTest = openFile(3)
    .then(toggle(2)).then(toggle(0)).then(toggle(3))
    .expect(observation.ids == [0, 2])
    .then(toggle(2)).then(toggle(0))
    .expect(not(observation.enabled))
    .then(toggle(1)).then(openFile(2))
    .expect(not(observation.enabled))
    .then(toggle(2)).then(toggle(1))
    .expect(observation.ids == [1])
    .then(openFile(0)).then(toggle(0))
    .expect(not(observation.enabled))
}
