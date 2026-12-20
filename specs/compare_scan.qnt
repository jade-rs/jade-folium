module compare_scan {
  var command: {ocr: bool}
  var observation: {oldPages: List[int], newPages: List[int], oldPrice: bool, newPrice: bool, newClause: bool}

  action check(useOcr) = all {
    command' = {ocr: useOcr},
    observation' = {
      oldPages: [1, 0],
      newPages: [1, 2],
      oldPrice: useOcr,
      newPrice: useOcr,
      newClause: useOcr,
    },
  }

  run scanTest = check(false).then(check(true))
}
