module deploy {
  var command: {version: str}
  var observation: {version: str, identifier: str, destination: str, upgrade: bool, pages: int}
  action check(v) = all {
    command' = {version: v},
    observation' = {version:v, identifier:"rs.jade.folium.pkg", destination:"/Applications", upgrade:true, pages:2},
  }
  run deployTest = check("0.1.0").then(check("0.1.1"))
}
