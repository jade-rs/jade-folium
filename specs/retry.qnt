module retry {
  var command: {operation: str}
  var observation: {ocr: int, translated: int, failed: bool, canSave: bool}

  action start = all {
    command' = {operation: "open"},
    observation' = {ocr: 0, translated: 0, failed: false, canSave: false},
  }

  // Both workers time out on page two of the first attempt.
  action process(operation, timeout) = {
    val completed = if (timeout) 1 else 2
    val translated = if (operation == "translate") completed else 0
    all {
      command' = {operation: operation},
      observation' = {
        ocr: if (operation == "ocr") completed else observation.ocr,
        translated: translated, failed: timeout, canSave: translated == 2
      },
    }
  }

  run retryTest = start
    .then(process("ocr", true))
    .then(process("ocr", false))
    .then(process("translate", true))
    .then(process("translate", false))
}
