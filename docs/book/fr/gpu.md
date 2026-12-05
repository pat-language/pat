# Le GPU : `std.gpu`

## Pourquoi un module GPU

Pour les gros calculs vectoriels (matrices, images, signaux), le GPU fait en quelques millisecondes ce qu'un CPU mettrait des secondes à faire. Pat y accède par **`std.gpu`**, au-dessus de la crate Rust `wgpu` — donc portable : Vulkan, Metal, DX12 (pas de CUDA). Le shim C (`runtime/gpu-shim`) est le cœur unsafe ; la coquille pat (`runtime/std/gpu.pat`) est sûre : propriété et canal d'erreur y sont appliqués. **Modes compilés seulement** : `patc` lie la bibliothèque statique du shim (compilée à la demande, cachée dans `target/`), `pat run` charge la bibliothèque partagée pour le JIT ; l'interpréteur (`--interp`) et la cible wasm ne connaissent pas `std.gpu`. Le shim demande à l'adaptateur les fonctions qu'il a — matrices coopératives, `float16`, sous-groupes, entiers 64 bits — et un noyau qui en a besoin sur une carte qui ne les a pas est refusé à la compilation, par un `GpuError`.

## Les noyaux en pat : `@kernel`

Un noyau de calcul s'écrit **en pat**, avec `@kernel def`. Le vérificateur limite la fonction à des paramètres `GpuBuffer[T]` (T de largeur fixe, voir ci-dessous), `AtomicBuffer[T]`, `Workgroup[T, N]`, des scalaires et au plus un identifiant d'invocation `simd[int, 4]`, avec un résultat `none` — sans `throws`, sans allocation, sans closure, sans `unsafe` — puis la traduit en **WGSL**, le langage de shaders que la carte exécute réellement. Un tampon déclaré sans `var` est en **lecture seule** dans le noyau ; déclaré `var` (`c: var GpuBuffer[float32]`), il est lié en lecture-écriture (`read_write`) et le noyau peut y écrire. `nom__wgsl()` rend cette source traduite, et `kernel(dev, nom__wgsl(), "nom")` la compile :

```pat
"""std.gpu: a vector add with the kernel written in pat."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def add(a: GpuBuffer[float32], b: GpuBuffer[float32], c: var GpuBuffer[float32], id: simd[int, 4]):
    """c[i] = a[i] + b[i] for this invocation's i.

    a: the first buffer.
    b: the second.
    c: the output.
    id: the global invocation id (lane 0 is the element index).
    """
    var i = id[0]
    if i < len(c):
        c[i] = a[i] + b[i]

def main() throws GpuError:
    """Add two vectors on the GPU with a pat kernel.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 256
    var a: list[float32] = []
    var b: list[float32] = []
    for i in range(n):
        a.append(float32(i * 1.5))
        b.append(float32(i * 0.5))
    var ba: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bb: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bc: GpuBuffer[float32] = gpu_buffer(dev, n)
    ba.write(a)
    bb.write(b)
    var k = kernel(dev, add__wgsl(), "add")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, (n + 63) / 64, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[1], c[255])
    var s = 0.0
    for x in c:
        s = s + float(x)
    print(s)
```

```sh
$ pat run gpu_kernel_pat.pat
0.0 2.0 510.0
65280.0
```

Côté hôte : `gpu()` ouvre l'adaptateur, `gpu_buffer(dev, n)` alloue un tampon (libéré au drop), `write`/`read` transfèrent des listes (`write_array`/`read_array` avec une `ndarray`), `dispatch(k, bufs, x, y, z)` exécute le noyau sur x×y×z workgroups et attend. Les tampons de la liste sont liés comme stockages aux bindings 0..n-1, tous du même type T ; pour mélanger des types dans une exécution, on enregistre un **batch** : `var b = dev.batch()`, `b.run(k, [bx.arg(), bc.arg()], params, wgx, wgy, wgz)`, puis `b.submit()` (attend) ou `b.commit()` (n'attend pas).

Le type d'un tampon de noyau est un type à largeur fixe — `int32`, `uint32`, `float32` (4 octets), `float16` (2 octets) ou `uint64` (8 octets) — pas `int`, que le CPU tient sur 8 octets :

```pat
"""A kernel buffer's element is a fixed-width type, not int."""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def bad(a: GpuBuffer[int], o: GpuBuffer[int32], id: simd[int, 4]):
    """o[i] = a[i] — refused: GpuBuffer[int] in a kernel.

    a: the input.
    o: the output.
    id: the invocation.
    """
    var i = id[0]
    if i < len(a):
        o[i] = int32(a[i])

def main() throws GpuError:
    """Run.

    throws GpuError: no device.
    """
    var dev = gpu()
```

```sh
$ pat run gpu_bad_int.pat
gpu_bad_int.pat:5:1: error: @kernel `bad`: parameter `a`: a kernel reads GpuBuffer[int] as 32-bit words: the host holds 8-byte ints, use GpuBuffer[int32]
```

Dans un noyau, `int` vaut `i32` et `float` vaut `f32` (WGSL n'a pas de 64 bits, sauf `uint64` ci-dessous) ; l'arithmétique entière **enveloppe** (seul endroit où elle ne panique pas) ; une division entière par zéro rend le dividende et le reste 0 (`42 / 0` vaut 42 et `42 % 0` vaut 0 dans un noyau) ; `len(buf)` est le `arrayLength` de WGSL. Un paramètre `simd[int, 4]` nommé `local_id` ou `group_id` donne la place dans le workgroup, tout autre nom l'identifiant global. La mémoire partagée du workgroup se déclare par un paramètre `Workgroup[T, N]`, avec `workgroup_barrier()` pour synchroniser, et `@kernel(WorkgroupSize[X, Y, Z])` règle la taille du workgroup (64 x 1 x 1 par défaut). `buf[i] += x`, `range(n)`, `range(lo, hi, step)`, `//`, `%`, `**` et les constantes de module fonctionnent dans un noyau ; les fonctions de `std.math` (`sqrt`, `exp`, `tanh`, `fma`...) s'y appellent, sur `float32` comme `float16`.

### Paramètres scalaires et `__params`

Un noyau accepte des **paramètres scalaires** dans sa signature — `n: int`, `step: float32`, `b: bool`, `uint32`, `uint64`... — à côté des tampons. Le host les empaquette avec le `<nom>__params(...)` généré (un mot de 32 bits par scalaire, deux pour un `uint64`), passé à `b.run(...)` ou en dernier argument de `dispatch` — plus de liste `list[uint32]` faite à la main avec `f32_bits`. Un scalaire est une variable locale du noyau, relisable (`n: var int` la rend propre au noyau).

### Fonctions de noyau

Une `@kernel def` avec un **résultat** est une fonction de noyau : `@kernel def sigmoid(x: float32) -> float32`, appelable d'un noyau (d'un point d'entrée ou d'une autre fonction de noyau), avec `return` sur chaque chemin ; elle n'est pas compilée pour le CPU. `uint64` est un vrai type 64 bits dans un noyau : élément de tampon, scalaire, paramètre ou résultat de fonction de noyau. L'exemple suivant réunit ces commodités — constante de module, `buf[i] += x`, `range(lo, hi, step)`, appel de fonction de noyau, tampon `uint64` :

```pat
"""std.gpu: kernel functions, scalar parameters, uint64, conveniences."""

from std.gpu import gpu, gpu_buffer, kernel, GpuError, GpuBuffer

K = 3

@kernel
def square_plus(x: float32, k: int) -> float32:
    """x * x + k, as a kernel function (a result, called from kernels only).

    x: the value.
    k: the constant added.
    returns: x * x + k.
    """
    return x * x + float32(k)

@kernel
def demo(
    a: var GpuBuffer[int32],
    o: var GpuBuffer[float32],
    u: var GpuBuffer[uint64],
    id: simd[int, 4],
):
    """Augmented assignment, a kernel function, a uint64 word, a stepped range.

    a: the inputs (modified in place).
    o: square_plus of each a[i] + 1; the last word holds the range's sum.
    u: each a[i] + 1 at 64 bits, times 2^40.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(a):
        a[i] += 1
        o[i] = square_plus(float32(a[i]), K)
        u[i] = uint64(a[i]) * uint64(1099511627776)
    var s = 0
    for j in range(0, 10, 3):
        s += j
    if i == 0:
        o[len(o) - 1] = float32(s)

def main() throws GpuError:
    """Run the conveniences.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 4
    var a: list[int32] = [int32(1), int32(2), int32(3), int32(4)]
    var ba: GpuBuffer[int32] = gpu_buffer(dev, n)
    var bo: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bu: GpuBuffer[uint64] = gpu_buffer(dev, n)
    ba.write(a)
    var k = kernel(dev, demo__wgsl(), "demo")
    var b = dev.batch()
    b.run(k, [ba.arg(), bo.arg(), bu.arg()], [], 1, 1, 1)
    b.submit()
    var o = bo.read()
    var u = bu.read()
    print(o)
    print(u[0])
```

```sh
$ pat run gpu_kfns.pat
[7.0, 12.0, 19.0, 18.0]
2199023255552
```

(`a[i] += 1` puis `square_plus` donnent 2²+3=7, 3²+3=12, 4²+3=19 ; le dernier mot d'`o` reçoit la somme du `range(0, 10, 3)`, soit 0+3+6+9=18 ; `u[0]` est 2 × 2^40 = 2199023255552 en `uint64`.)

## Atomiques et sous-groupes dans le noyau pat

Un paramètre `cnt: AtomicBuffer[uint32]` (ou `int32`) déclare un tampon de mots **atomiques** (WGSL `array<atomic<T>>`) : côté hôte on passe un simple `GpuBuffer[uint32]` (même `.arg()`), et dans le noyau seules les méthodes écrivent — `cnt.add(i, v)`, `sub`, `max`, `min`, `bit_and`, `bit_or`, `bit_xor`, `exchange`, `compare_exchange`, `load`, `store` (`cnt[i]` en direct est une erreur de compilation). Le compteur de l'ancienne section WGSL devient un noyau pat, avec sa limite passée en scalaire :

```pat
"""std.gpu: atomics in a pat kernel — count the values above a limit."""

from std.gpu import AtomicBuffer, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def count(x: GpuBuffer[float32], cnt: AtomicBuffer[uint32], limit: float32, id: simd[int, 4]):
    """Add one to the counter word for each value above the limit.

    x: the values.
    cnt: the counter (one atomic word).
    limit: the limit, a scalar parameter.
    id: the global invocation id.
    """
    var i = id[0]
    if i < len(x) and x[i] > limit:
        cnt.add(0, uint32(1))

def main() throws GpuError:
    """Count 0.0..255.0 above 10.0.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 256
    var xs: list[float32] = []
    for i in range(n):
        xs.append(float32(i))
    var bx: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bc: GpuBuffer[uint32] = gpu_buffer(dev, 1)
    bx.write(xs)
    bc.write([uint32(0)])
    var k = kernel(dev, count__wgsl(), "count")
    var b = dev.batch()
    b.run(k, [bx.arg(), bc.arg()], count__params(float32(10.0)), (n + 63) / 64, 1, 1)
    b.submit()
    print(bc.read()[0])
```

```sh
$ pat run gpu_count.pat
245
```

Les **sous-groupes** — l'ensemble d'invocations d'un workgroup que la carte exécute ensemble — ont leurs fonctions dans le noyau : `subgroup_add(x)`, `subgroup_mul`, `subgroup_min`, `subgroup_max`, `subgroup_and`/`or`/`xor`, `subgroup_all`/`any`, les sommes exclusives et inclusives, `subgroup_ballot(c)`, les `subgroup_broadcast*` et `subgroup_shuffle*`, plus `subgroup_size()` et `subgroup_invocation()` ; `subgroup_barrier()` synchronise. La taille d'un sous-groupe est celle de la carte (32 ici) et pat ne suppose aucune taille. Une réduction de sous-groupe, écrite par la première invocation de chaque sous-groupe :

```pat
"""std.gpu: subgroup reductions in a pat kernel."""

from std.gpu import (
    gpu,
    gpu_buffer,
    kernel,
    dispatch,
    GpuError,
    GpuBuffer,
    subgroup_add,
    subgroup_invocation,
    subgroup_size,
)

@kernel(WorkgroupSize[32, 1, 1])
def k_sum(x: GpuBuffer[int32], o: var GpuBuffer[int32], id: simd[int, 4]):
    """Each subgroup sums its values; the first invocation of each writes.

    x: one value per invocation.
    o: the subgroup sums, at the first invocation's index.
    id: the global invocation id.
    """
    var i = id[0]
    var s = subgroup_add(x[i])
    if subgroup_invocation() == 0:
        o[i] = int32(s)
        o[i + 1] = int32(subgroup_size())

def main() throws GpuError:
    """Sum 0..31 in one workgroup.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 32
    var xs: list[int32] = []
    for i in range(n):
        xs.append(int32(i))
    var bx: GpuBuffer[int32] = gpu_buffer(dev, n)
    var bo: GpuBuffer[int32] = gpu_buffer(dev, n)
    bx.write(xs)
    var k = kernel(dev, k_sum__wgsl(), "k_sum")
    var bufs = [bx, bo]
    dispatch(k, bufs, 1, 1, 1)
    var o = bufs[1].read()
    print(o[0], o[1])
```

```sh
$ pat run gpu_subgroup.pat
496 32
```

(0+1+…+31 = 496, et la taille de sous-groupe de cette carte est 32.)

## Les matrices coopératives : `CoopMat` dans un noyau pat

Pour multiplier des tuiles sur les **tensor cores**, le noyau pat dispose de `CoopMat[M, N, T, Role]` (8x8 ou 16x16, `float16` ou `float32`, rôle `A`, `B` ou `C`) ; `coop_load(buf, offset, stride)` lit la tuile, `coop_mul_add(a, b, c)` calcule `c + a * b`, `coop_store` la réécrit. L'émetteur ajoute les `enable` nécessaires et cale le workgroup sur la tuile :

```pat
"""std.gpu level 3: an 8x8 f16 matmul on the tensor cores, in a pat kernel."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

@kernel
def matmul8(
    a: GpuBuffer[float16],
    b: GpuBuffer[float16],
    c: var GpuBuffer[float16],
    id: simd[int, 4],
):
    """c = a * b as one 8x8 f16 cooperative matrix per workgroup.

    a: the left matrix.
    b: the right matrix.
    c: the output.
    id: the global invocation id.
    """
    var ma: CoopMat[8, 8, float16, A] = coop_load(a, 0, 8)
    var mb: CoopMat[8, 8, float16, B] = coop_load(b, 0, 8)
    var acc: CoopMat[8, 8, float16, C] = coop_mat()
    acc = coop_mul_add(ma, mb, acc)
    coop_store(c, 0, 8, acc)

F16_1 = 0x3C00
F16_2 = 0x4000

def main() throws GpuError:
    """Multiply two 8x8 f16 matrices of 1.0 by 2.0.

    throws GpuError: no device, or no cooperative-matrix support.
    """
    var dev = gpu()
    var n = 64
    var a: list[uint16] = []
    var b: list[uint16] = []
    for i in range(n):
        a.append(uint16(F16_1))
        b.append(uint16(F16_2))
    var ba: GpuBuffer[uint16] = gpu_buffer(dev, n)
    var bb: GpuBuffer[uint16] = gpu_buffer(dev, n)
    var bc: GpuBuffer[uint16] = gpu_buffer(dev, n)
    ba.write(a)
    bb.write(b)
    var k = kernel(dev, matmul8__wgsl(), "matmul8")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, 1, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[63])
```

```sh
$ pat run gpu_coopmat.pat
19456 19456
```

Chaque élément de `c` vaut 8 × 1.0 × 2.0 = 16.0, dont les bits f16 sont 0x4C00 = 19456. Côté hôte, les données f16 voyagent comme motifs `uint16` (1.0 = 0x3C00, 2.0 = 0x4000) dans des `GpuBuffer[uint16]`, que le noyau relie comme `array<f16>` de même taille en octets. `kernel(...)` compare les matrices du noyau à celles que la carte annonce, et un manque est un `GpuError` qui les nomme — demander du 16x16 à une carte Apple (8x8 seulement) donne :

```sh
$ pat run gpu_coop16.pat
GpuError: this device has no cooperative matrix coop_mat16x16<f16, A>: it multiplies 8 x 8 by 8 x 8 of F32 into F32, 8 x 8 by 8 x 8 of F16 into F16, 8 x 8 by 8 x 8 of F16 into F32
```

(le noyau `matmul16` est le même que ci-dessus avec `CoopMat[16, 16, ...]` ; `examples/gpu/matmul_kernel.pat` en est la version complète, `examples/gpu/tiled_matmul.pat` passe par la mémoire de workgroup pour les bords). Voir aussi `examples/gpu/coopmat.pat` pour la même multiplication écrite en WGSL pur.

## WGSL : écrire le noyau dans le langage du GPU

Tout ce qui précède s'écrit en pat. Le **WGSL** reste disponible pour écrire le noyau directement dans le langage de shaders : `kernel(dev, wgsl, "main")` le compile tel quel. La source se met dans une chaîne multiligne `"""..."""` — le même ajout de vecteurs qu'au début du chapitre, écrit en WGSL :

```pat
"""std.gpu: the same vector add, written in WGSL (triple-quoted source)."""

from std.gpu import dispatch, gpu, gpu_buffer, kernel, GpuError, GpuBuffer

WGSL = "\n@group(0) @binding(0) var<storage, read> a: array<f32>;\n@group(0) @binding(1) var<storage, read> b: array<f32>;\n@group(0) @binding(2) var<storage, read_write> c: array<f32>;\n@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {\n    let i = id.x;\n    if (i < arrayLength(&c)) {\n        c[i] = a[i] + b[i];\n    }\n}\n"

def main() throws GpuError:
    """Add two vectors on the GPU with a WGSL kernel.

    throws GpuError: no device, a WGSL error, or a failed dispatch.
    """
    var dev = gpu()
    var n = 256
    var a: list[float32] = []
    var b: list[float32] = []
    for i in range(n):
        a.append(float32(i * 1.5))
        b.append(float32(i * 0.5))
    var ba: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bb: GpuBuffer[float32] = gpu_buffer(dev, n)
    var bc: GpuBuffer[float32] = gpu_buffer(dev, n)
    ba.write(a)
    bb.write(b)
    var k = kernel(dev, WGSL, "main")
    var bufs = [ba, bb, bc]
    dispatch(k, bufs, (n + 63) / 64, 1, 1)
    var c = bufs[2].read()
    print(c[0], c[1], c[255])
    var s = 0.0
    for x in c:
        s = s + float(x)
    print(s)
```

```sh
$ pat run gpu_wgsl.pat
0.0 2.0 510.0
65280.0
```

On y a recours pour le contrôle total — extensions expérimentales, plusieurs points d'entrée, optimisations à la main. Les atomiques, les sous-groupes et les bitcasts n'en ont plus besoin : ils s'écrivent en pat (`AtomicBuffer`, `subgroup_*`, `f32_bits`/`f32_from_bits` dans le noyau). `examples/gpu/vec_add.pat` et `examples/gpu/coopmat.pat` sont d'autres noyaux en WGSL pur.

## Erreurs et disponibilité

Toutes les erreurs GPU — pas d'adaptateur, erreur WGSL, forme de matrice coopérative absente, dispatch échoué — sont des **`GpuError` déclarées**, attrapables avec `try`/`except` (chapitre sur les erreurs) :

```pat
"""Probe: is there a GPU adapter here?"""

from std.gpu import gpu, GpuError

def main():
    """Try to open the default device."""
    try:
        var dev = gpu()
        print("device:", dev.info())
    except GpuError as e:
        print("no GPU:", e.message())
```

```sh
$ pat run gpu_probe.pat
device: Apple M2 Pro (Metal)
```

(`dev.info()` décrit la carte de la machine qui exécute — ici une Apple M2 Pro via Metal ; sans adaptateur, c'est le `except` qui s'exécute.)

## Résumé

- Un noyau s'écrit en pat avec `@kernel def`, traduit en WGSL puis compilé par `kernel(dev, nom__wgsl(), "nom")` ; le WGSL pur reste possible (`kernel(dev, wgsl, "main")`, chaîne `"""..."""`).
- Tampons de noyau en types à largeur fixe : `int32`, `uint32`, `float32`, `float16`, `uint64` (`GpuBuffer[int]` est refusé, message à l'appui) ; un tampon sans `var` est en lecture seule dans le noyau, `var` le rend réinscriptible (`c: var GpuBuffer[...]`) ; scalaires dans la signature, empaquetés par `<nom>__params(...)` pour `b.run`/`dispatch` ; fonctions de noyau à résultat (`@kernel def f(...) -> ...`) ; `uint64` 64 bits dans le noyau ; `buf[i] += x`, `range` à pas, `//`, `%`, `**`, constantes de module.
- Atomiques (`AtomicBuffer[T]` + `add`/`exchange`/...) et sous-groupes (`subgroup_add`, `subgroup_ballot`, ...) s'écrivent dans le noyau pat.
- `CoopMat` + `coop_load`/`coop_mul_add`/`coop_store` pour les tensor cores ; les formes sont comparées à celles de la carte à la compilation, `GpuError` nommante sinon.
- Côté hôte : `gpu()`, `gpu_buffer(dev, n)`, `write`/`read` (ou `write_array`/`read_array`), `dispatch(k, bufs, x, y, z)`, batches `dev.batch()` / `b.run(...)` / `submit()`.
- Modes compilés seulement ; toutes les erreurs GPU sont des `GpuError` déclarées, attrapables.
