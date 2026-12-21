module translation {
  var command: {model: str, pages: int}
  var observation: {model: str, done: int, canSave: bool}
  var standard: int
  var compact: int

  action start = all {
    command' = {model: "standard", pages: 0},
    observation' = {model: "standard", done: 0, canSave: false},
    standard' = 0,
    compact' = 0,
  }

  action useModel(model, pages) = {
    val previous = if (model == "standard") standard else compact
    val done = if (previous > pages) previous else pages
    all {
      command' = {model: model, pages: pages},
      standard' = if (model == "standard") done else standard,
      compact' = if (model == "compact") done else compact,
      observation' = {model: model, done: done, canSave: done == 2},
    }
  }

  run translationTest = start
    .then(useModel("standard", 1))
    .then(useModel("compact", 0))
    .then(useModel("compact", 2))
    .then(useModel("standard", 0))
    .then(useModel("standard", 2))
    .then(useModel("compact", 0))
}
