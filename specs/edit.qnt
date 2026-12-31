// One history for page order and page contents. A page is its original number and its text.
module edit {
  type Page = {origin:int, text:str}
  var command: {kind:str, index:int, target:int, text:str}
  var observation: {pages:List[Page], undo:bool, redo:bool}

  pure val a = {origin:0, text:"alpha"}
  pure val b = {origin:1, text:"beta"}
  pure def edited(p, t) = {origin:p.origin, text:t}

  action step(kind, index, target, text, pages, undo, redo) = all {
    command' = {kind:kind, index:index, target:target, text:text},
    observation' = {pages:pages, undo:undo, redo:redo},
  }

  run editTest = step("start", 0, 0, "", [a, b], false, false)
    .then(step("move", 1, 0, "", [b, a], true, false))
    .then(step("text", 0, 0, "gamma", [edited(b, "gamma"), a], true, false))
    // A copy is a page of its own: changing it leaves the page it was made from.
    .then(step("duplicate", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, false))
    .then(step("text", 1, 0, "delta", [edited(b, "gamma"), edited(b, "delta"), a], true, false))
    .then(step("undo", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, true))
    .then(step("undo", 0, 0, "", [edited(b, "gamma"), a], true, true))
    .then(step("undo", 0, 0, "", [b, a], true, true))
    // Refused edits leave the history alone, including what can be redone.
    .then(step("move", 5, 0, "", [b, a], true, true))
    .then(step("text", 7, 0, "lost", [b, a], true, true))
    .then(step("redo", 0, 0, "", [edited(b, "gamma"), a], true, true))
    .then(step("redo", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, true))
    .then(step("redo", 0, 0, "", [edited(b, "gamma"), edited(b, "delta"), a], true, false))
    .then(step("redo", 0, 0, "", [edited(b, "gamma"), edited(b, "delta"), a], true, false))
    .then(step("save", 0, 0, "", [edited(b, "gamma"), edited(b, "delta"), a], true, false))
    // A new edit after undo drops what could be redone.
    .then(step("undo", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, true))
    .then(step("remove", 0, 0, "", [edited(b, "gamma"), a], true, false))
    .then(step("redo", 0, 0, "", [edited(b, "gamma"), a], true, false))
    // A crash loses nothing: the edits are repeated on the original, without the redo branch.
    .then(step("undo", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, true))
    .then(step("recover", 0, 0, "", [edited(b, "gamma"), edited(b, "gamma"), a], true, false))
    .then(step("remove", 2, 0, "", [edited(b, "gamma"), edited(b, "gamma")], true, false))
    .then(step("remove", 0, 0, "", [edited(b, "gamma")], true, false))
    .then(step("remove", 0, 0, "", [edited(b, "gamma")], true, false))
    .then(step("text", 0, 0, "omega", [edited(b, "omega")], true, false))
    .then(step("save", 0, 0, "", [edited(b, "omega")], true, false))
}
