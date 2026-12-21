module mcp {
  var phase: str
  var command: {op: str}
  var observation: {code: int, pages: int, failed: bool}

  action start = all {
    phase' = "new",
    command' = {op: "ping"},
    observation' = {code: 0, pages: 0, failed: false},
  }

  action send(op, code, pages, failed) = all {
    command' = {op: op},
    observation' = {code: code, pages: pages, failed: failed},
    phase' = if (op == "initialize" and phase == "new") "pending"
      else if (op == "ready" and phase == "pending") "ready"
      else phase,
  }

  action inspect = if (phase == "ready")
    send("inspect", 0, 2, false)
    else send("inspect", -32002, 0, false)

  run mcpTest = start
    .then(inspect)
    .then(send("initialize", 0, 0, false))
    .then(inspect)
    .then(send("ready", 0, 0, false))
    .then(send("initialize", -32600, 0, false))
    .then(send("list", 0, 0, false))
    .then(send("unknown", -32601, 0, false))
    .then(send("badTool", -32602, 0, false))
    .then(send("override", -32602, 0, false))
    .then(send("modelOnInspect", -32602, 0, false))
    .then(send("invalidModel", -32602, 0, false))
    .then(send("missingCompactInput", 0, 0, true))
    .then(send("escape", 0, 0, true))
    .then(inspect)
    .then(inspect)
    .then(send("malformed", -32700, 0, false))
    .then(send("oversize", -32600, 0, false))
    .then(inspect)
}
