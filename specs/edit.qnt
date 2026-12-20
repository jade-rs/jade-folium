module edit {
  var command: {kind:str, index:int, target:int}
  var observation: {pages:List[int], undo:bool, redo:bool, changed:bool}

  action step(kind, index, target, pages, undo, redo) = all {
    command' = {kind:kind, index:index, target:target},
    observation' = {pages:pages, undo:undo, redo:redo, changed:pages != [0,1]},
  }

  run editTest = step("start", 0, 0, [0,1], false, false)
    .then(step("move", 1, 0, [1,0], true, false))
    .then(step("duplicate", 0, 0, [1,1,0], true, false))
    .then(step("undo", 0, 0, [1,0], true, true))
    .then(step("move", 5, 0, [1,0], true, true))
    .then(step("redo", 0, 0, [1,1,0], true, false))
    .then(step("remove", 2, 0, [1,1], true, false))
    .then(step("undo", 0, 0, [1,1,0], true, true))
    .then(step("move", 0, 2, [1,0,1], true, false))
    .then(step("redo", 0, 0, [1,0,1], true, false))
    .then(step("save", 0, 0, [1,0,1], true, false))
    .then(step("remove", 0, 0, [0,1], true, false))
    .then(step("remove", 0, 0, [1], true, false))
    .then(step("remove", 0, 0, [1], true, false))
    .then(step("save", 0, 0, [1], true, false))
}
