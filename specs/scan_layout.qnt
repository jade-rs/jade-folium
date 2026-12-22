module scan_layout {
  var command: {page: int, query: str}
  var observation: {hits: int, vertical: bool, column: int}

  action search(page, query, column, vertical) = all {
    command' = {page: page, query: query},
    observation' = {hits: 1, vertical: vertical, column: column},
  }

  run scan_layoutTest = search(1, "120,000", 1, false)
    .then(search(1, "2027年1月31日", 1, false))
    .then(search(2, "業務委託契約書", 3, true))
    .then(search(2, "契約期間", 2, true))
    .then(search(2, "株式会社青葉", 1, true))
    .then(search(3, "AB-2001", 1, false))
    .then(search(3, "2027年7月", 2, false))
    .then(search(3, "112,000", 3, false))
}
