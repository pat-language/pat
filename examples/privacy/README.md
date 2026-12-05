# privacy — `private` fields across modules

Two files (not in the sweep, which runs `examples/*.pat`): `car.pat`
defines `Car` with a `private model` field and a `@constructor(Car)`
factory; `main.pat` imports it. From `main.pat`, `a.model` is a compile
error and `Car("ada", "Sport")` errors naming `new_car`; `Car("ada")`
works (the private field takes its default).

    pat run examples/privacy/main.pat
