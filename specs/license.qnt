module license {
  var command: {kind: str, now: int}
  var observation: {status: str, accepted: bool}

  action check(kind, now, status, accepted) = all {
    command' = {kind: kind, now: now},
    observation' = {status: status, accepted: accepted},
  }

  run licenseTest = check("status", 99, "missing", true)
    .then(check("activate", 99, "missing", false))
    .then(check("activate", 100, "active", true))
    .then(check("status", 99, "not_yet_valid", true))
    .then(check("invalidSignature", 150, "active", false))
    .then(check("status", 199, "active", true))
    .then(check("status", 200, "expired", true))
    .then(check("activate", 200, "expired", false))
    .then(check("renew", 200, "active", true))
    .then(check("remove", 201, "missing", true))
    .then(check("remove", 202, "missing", true))
}
