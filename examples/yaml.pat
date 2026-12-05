"""std.yaml: configuration files read into Json values, and written back.

Reads a program's parameter file, a file with anchors, merge
keys, flow collections and block scalars, a stream of three documents,
the plain scalars the two schemas type differently, and malformed texts
(each error names its line and column); writes values back with
yaml_dumps and reads them again.
"""

from std.yaml import yaml_dumps, yaml_loads, yaml_loads_all
from std.json import Json, json_dumps

PARAMS = "general:\n  seed: 42                     # the run's seed\n  algo: ga\n  language: bin,ratio,pow2,ter\n  data_type_epsilon: 1e-5\n  k_penalty : 0.0001\n  gpu: false\ndata:\n  X: \"samples/Qin2014/Xtrain.tsv\"\n  classes:\n  - 'healthy'\n  - \"cirrhosis\"\n  - unknown\n  feature_annotations:\nga:\n  population_size: 5000\n  select_elite_pct: 2\n"

SERVICES = "defaults: &defaults\n  image: python:3.12\n  env: {LANG: C.UTF-8, DEBUG: \"0\"}\n  ports: [8080, 8443]\nweb:\n  <<: *defaults\n  command: |\n    gunicorn app:app\n    --workers 4\n  description: >\n    A web service\n    on two ports.\nworker:\n  <<: [*defaults, {image: \"python:3.11\"}]\n  queues: [high, low]\n"

STREAM = "--- first\n---\n- 1\n- two\n...\n--- {three: 3}\n"

SCALARS = "[~, null, true, yes, on, 012, 0o12, 0x1F, 1_000, 1:30, 1e3, 1.5e3, .inf, -.inf, 2001-12-14, \"quoted\", !!str 12]"

BAD = [
    "a: 1\n b: 2\n",
    "key: \"open\n",
    "- a\nb: c\n",
    "a:\n\t- b\n",
    "x: [1, 2\ny: 3\n",
    "a: *nowhere\n",
    "? [a, b]\n: c\n",
    "one\n---\ntwo\n",
]

def show(title: str, v: Json):
    """Print a value as JSON under a title.

    title: what it is.
    v: the value.
    """
    print(f"{title}: {json_dumps(v)}")

def main() throws ValueError:
    """Read and write the examples.

    throws ValueError: an example is refused where it should be read.
    """
    var p = yaml_loads(PARAMS)
    show("params", p)
    var general = p.get("general").unwrap()
    print(f"seed {general.get("seed").unwrap().as_int().unwrap()}")
    print(f"epsilon {general.get("data_type_epsilon").unwrap().as_float().unwrap()}")
    var classes = p.get("data").unwrap().get("classes").unwrap().as_list().unwrap()
    print(f"{len(classes)} classes, the first {classes[0].as_str().unwrap()}")
    print(
        f"annotations null: {p.get("data").unwrap().get("feature_annotations").unwrap().is_null()}",
    )
    var s = yaml_loads(SERVICES)
    show("services", s)
    print(yaml_dumps(s))
    var docs = yaml_loads_all(STREAM)
    print(f"{len(docs)} documents")
    for d in docs:
        show("document", d)
    show("core", yaml_loads(SCALARS))
    show("pyyaml", yaml_loads(SCALARS, pyyaml = true))
    for t in BAD:
        try:
            show("read", yaml_loads(t))
        except ValueError as e:
            print(f"refused: {e.message()}")
    var back = yaml_dumps(p)
    print(back)
    print(f"round trip: {json_dumps(yaml_loads(back)) == json_dumps(p)}")
    show(
        "odd strings",
        yaml_loads(
            yaml_dumps(
                yaml_loads(
                    "[\"\", \"yes\", \"12\", \"a: b\", \"- x\", \"tab\\there\", \"#c\", \"null\", \" lead\"]",
                ),
            ),
        ),
    )
