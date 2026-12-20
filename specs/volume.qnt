module volume {
  var command: {count: int}
  var observation: {completed: int, pages: int, pending: int, saved: bool}

  action inspect(count, done) = all {
    command' = {count: count},
    observation' = {completed: done, pages: 2 * done, pending: 100 - done, saved: done < 100},
  }

  run volumeTest = inspect(0, 0).then(inspect(33, 33)).then(inspect(0, 33)).then(inspect(67, 100))
}
