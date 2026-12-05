# Le GPU : `std.gpu`

## Pourquoi un module GPU

Pour les gros calculs vectoriels (matrices, images, signaux), le GPU fait en quelques millisecondes ce qu'un CPU mettrait des secondes à faire. Pat y accède par **`std.gpu`**, au-dessus de la crate Rust `wgpu` — donc portable : Vulkan, Metal, DX12 (pas de CUDA). Le shim C (`runtime/gpu-shim`) est le cœur unsafe ; la coquille pat (`runtime/std/gpu.pat`) est sûre : propriété et canal d'erreur y sont appliqués. **Modes compilés seulement** : `patc` lie la bibliothèque statique du shim (compilée à la demande, cachée dans `target/`), `pat run` charge la bibliothèque partagée pour le JIT ; l'interpréteur (`--interp`) et la cible wasm ne connaissent pas `std.gpu`. Le shim demande à l'adaptateur les fonctions qu'il a — matrices coopératives, `float16`, sous-groupes, entiers 64 bits — et un noyau qui en a besoin sur une carte qui ne les a pas est refusé à la compilation, par un `GpuError`.

## Les noyaux en pat : `@kernel`

Un noyau de calcul s'écrit **en pat**, avec `@kernel def`. Le vérificateur limite la fonction à des paramètres `GpuBuffer[T]` (T de largeur fixe, voir ci-dessous), `AtomicBuffer[T]`, `Workgroup[T, N]`, des scalaires et au plus un identifiant d'invocation `simd[int, 4]`, avec un résultat `none` — sans `throws`, sans closure, sans `unsafe` (un tableau local de taille fixe `[x] * N` est admis, voir ci-dessous) — puis la traduit en **WGSL**, le langage de shaders que la carte exécute réellement. Un tampon déclaré sans `var` est en **lecture seule** dans le noyau ; déclaré `var` (`c: var GpuBuffer[float32]`), il est lié en lecture-écriture (`read_write`) et le noyau peut y écrire. `nom__wgsl()` rend cette source traduite, et `kernel(dev, nom__wgsl(), "nom")` la compile :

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

Côté hôte : `gpu()` ouvre l'adaptateur, `gpu_buffer(dev, n)` alloue un tampon (libéré au drop), `write`/`read` transfèrent des listes (`write_array`/`read_array` avec une `ndarray`), `dispatch(k, bufs, x, y, z)` exécute le noyau sur x×y×z workgroups et attend. Les tampons de la liste sont liés comme stockages aux bindings 0..n-1, tous du même type T ; pour mélanger des types dans une exécution, on enregistre un **batch** : `var b = dev.batch()`, `b.run(k, [bx.arg(), bc.arg()], params, wgx, wgy, wgz)`, puis `b.submit()` (attend) ou `b.commit()` (n'attend pas). `read` ramène tout le tampon ; **`read_range(offset, n)`** ne copie que `n` éléments depuis l'élément `offset` (une plage hors du tampon lève un `GpuError`), et **`read_range_into(p, offset, n)`** / **`write_range_from(p, offset, n)`** copient une plage vers ou depuis une mémoire du programme, dans un bloc `unsafe` comme `read_into`/`write_from`. Un batch accepte aussi un dispatch **indirect** : **`b.run_indirect(k, args, params, counts, offset)`** lit au moment de l'exécution trois mots `uint32` (x, y, z) du tampon `counts` à partir de l'octet `offset` — par exemple des compteurs de workgroups écrits par un noyau d'un batch précédent (un compte de 0 ne lance aucun workgroup).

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

Dans un noyau, `int` vaut `i32` et `float` vaut `f32` (WGSL n'a pas de 64 bits, sauf `uint64` ci-dessous) ; l'arithmétique entière **enveloppe** (seul endroit où elle ne panique pas) ; une division entière par zéro rend le dividende et le reste 0 (`42 / 0` vaut 42 et `42 % 0` vaut 0 dans un noyau) ; `len(buf)` est le `arrayLength` de WGSL. Un paramètre `simd[int, 4]` nommé `local_id` ou `group_id` donne la place dans le workgroup, tout autre nom l'identifiant global. La mémoire partagée du workgroup se déclare par un paramètre `Workgroup[T, N]`, avec `workgroup_barrier()` pour synchroniser, et `@kernel(WorkgroupSize[X, Y, Z])` règle la taille du workgroup (64 x 1 x 1 par défaut). `Workgroup[uint64, N]` est admis : des mots de 64 bits en mémoire de workgroup, sur une carte qui a `SHADER_INT64`. `buf[i] += x`, `range(n)`, `range(lo, hi, step)`, `//`, `%`, `**` et les constantes de module fonctionnent dans un noyau ; les fonctions de `std.math` (`sqrt`, `exp`, `tanh`, `fma`...) s'y appellent, sur `float32` comme `float16`.

Un **tableau local de taille fixe** s'écrit `[x] * N`, N un littéral entier ou une constante de module : `var s = [uint32(0)] * 16` déclare 16 mots, lus et écrits par élément (`s[i]`, `s[i] = v`, `s[i] += v`), `len(s)` en rend la longueur ; `[a, b] * 4` répète les deux éléments en ordre. Un `for i in range(a, b)` à bornes littérales de 1 à 16 pas, dont le corps indexe un tel tableau, est **déroulé** : chaque indice devient une constante et le tableau reste dans des registres. Dans un noyau, un **`simd[T, 4]` se combine avec un scalaire** de son type de lane, des deux côtés : `+ - * /` et, sur des lanes entières, `& | ^ << >>` — le scalaire est placé dans chaque lane (le compte d'un décalage est le même dans chaque lane, pris modulo 32) ; `==` et `!=` de deux vecteurs rendent **un seul booléen** (vrai quand chaque lane est égale, resp. quand une lane diffère).

Sur le CPU, `simd[T, N]` est un type à part entière — N lanes d'un type numérique, calculées ensemble, `Copy` — et une **liste de valeurs `simd`** fonctionne dans tous les modes, l'interpréteur compris :

```pat
"""A list of simd values works in every mode."""

def main():
    """Build, change and read a list of vectors."""
    var r: simd[uint32, 4] = simd([uint32(1), uint32(2), uint32(3), uint32(4)])
    var a = [r, r * uint32(10)]
    a[0] = r + uint32(100)
    print(a[0][1], a[1][3], len(a))
    for v in a:
        print(v.sum())
```

```sh
$ pat run --interp simd_list.pat
102 40 2
410
100
$ pat run simd_list.pat
102 40 2
410
100
```

### Paramètres scalaires et `__params`

Un noyau accepte des **paramètres scalaires** dans sa signature — `n: int`, `step: float32`, `b: bool`, `uint32`, `uint64`... — à côté des tampons. Le host les empaquette avec le `<nom>__params(...)` généré (un mot de 32 bits par scalaire, deux pour un `uint64`), passé à `b.run(...)` ou en dernier argument de `dispatch` — plus de liste `list[uint32]` faite à la main avec `f32_bits`. Un scalaire est une variable locale du noyau, relisable (`n: var int` la rend propre au noyau).

### Fonctions de noyau

Une `@kernel def` avec un **résultat** est une fonction de noyau : `@kernel def sigmoid(x: float32) -> float32`, appelable d'un noyau (d'un point d'entrée ou d'une autre fonction de noyau), avec `return` sur chaque chemin ; elle n'est pas compilée pour le CPU. `uint64` est un vrai type 64 bits dans un noyau : élément de tampon, scalaire, paramètre ou résultat de fonction de noyau. Une fonction de noyau prend aussi **la mémoire de son appelant** : un `GpuBuffer[T]` en lecture, un `var GpuBuffer[T]` en écriture, un `AtomicBuffer[T]`, un `Workgroup[T, N]`, passés **par leur nom** — celui d'un paramètre du point d'entrée, ou d'une fonction de noyau qui les a reçus elle-même (WGSL n'a pas de paramètre tampon : l'émetteur écrit la fonction une fois par liste de tampons avec laquelle on l'appelle). Une fonction de noyau qui ne fait qu'écrire rend quand même une valeur, que l'appelant ignore (`_ = put(o, j, v)`). L'exemple suivant réunit ces commodités — constante de module, `buf[i] += x`, `range(lo, hi, step)`, appel de fonction de noyau, tampon `uint64` :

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

### Tableaux de taille fixe, `simd` avec un scalaire, tampons passés aux fonctions

L'exemple suivant réunit les autres commodités du noyau : un **tableau local de taille fixe** `var s = [uint32(0)] * 4` rempli par une boucle de 4 pas (déroulée) ; un **`simd[uint32, 4]` combiné au scalaire `K`** (décalages `<<` `>>` et `^`) ; **`Workgroup[uint64, 8]`**, la mémoire de workgroup en mots de 64 bits ; une **fonction de noyau qui lit le tampon de l'appelant par son nom** (`kf_add_k`) ; une **fonction qui ne fait qu'écrire**, rend quand même un `int` ignoré par `_ =` (`kf_put`) ; la **constante de module `K`** ; et `r != v`, comparaison de deux vecteurs qui rend un booléen :

```pat
"""std.gpu: fixed-size arrays, simd with a scalar, helpers with buffers."""

from std.gpu import gpu, gpu_buffer, kernel, workgroup_barrier, GpuError, GpuBuffer, Workgroup

K = uint32(3)

@kernel
def kf_add_k(x: GpuBuffer[uint32], i: int) -> uint32:
    """A kernel function reading its caller's buffer by name.

    x: the buffer.
    i: the element.
    returns: x[i] plus the module constant K.
    """
    return x[i] + K

@kernel
def kf_put(o: var GpuBuffer[uint32], i: int, v: uint32) -> int:
    """A kernel function that only writes still returns a value.

    o: the buffer.
    i: the element.
    v: its value.
    returns: i + 1 (the caller discards it: `_ = kf_put(...)`).
    """
    o[i] = v
    return i + 1

@kernel(WorkgroupSize[8, 1, 1])
def demo(
    a: GpuBuffer[uint32],
    o: var GpuBuffer[uint32],
    w: Workgroup[uint64, 8],
    id: simd[int, 4],
    local_id: simd[int, 4],
):
    """Fixed-size array, unrolled loop, simd with a scalar, helpers, uint64 workgroup.

    a: the words.
    o: one word an invocation.
    w: the workgroup's 64-bit words.
    id: the global invocation id.
    local_id: the invocation in its workgroup.
    """
    var i = id[0]
    var l = local_id[0]
    if i < len(o):
        var s = [uint32(0)] * 4
        for j in range(4):
            s[j] = kf_add_k(a, (i + j) % len(a))
        var v: simd[uint32, 4] = simd([s[0], s[1], s[2], s[3]])
        var r = (v << K) | (v >> uint32(29))
        w[l] = uint64(r[0] + r[1] + r[2] + r[3])
        workgroup_barrier()
        _ = kf_put(o, i, r[0] ^ uint32(w[l]))
        if r != v:
            o[i] += uint32(1)

def main() throws GpuError:
    """Run the kernel on one workgroup of 8.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var a: list[uint32] = []
    for i in range(8):
        a.append(uint32(10 * (i + 1)))
    var ba: GpuBuffer[uint32] = gpu_buffer(dev, 8)
    var bo: GpuBuffer[uint32] = gpu_buffer(dev, 8)
    ba.write(a)
    var k = kernel(dev, demo__wgsl(), "demo")
    var b = dev.batch()
    b.run(k, [ba.arg(), bo.arg()], [], 1, 1, 1)
    b.submit()
    print(bo.read())
```

```sh
$ pat run gpu_kadd.pat
[1001, 1145, 1801, 1561, 2345, 1721, 1097, 1625]
```

(chaque invocation `i` remplit le tableau `s` des quatre mots `a[i..i+3] + K`, tourne chaque lane de 3 bits dans `r`, range la somme des lanes dans `w[l]`, écrit `r[0] ^ w[l]` dans `o[i]`, puis ajoute 1 : la rotation donne un vecteur différent de `v`.)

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

## Trier sur la carte : `gpu_sorter`

`std.gpu` trie aussi **sur la carte**, les paires restant sur le device : `gpu_sorter(dev)` compile une fois les noyaux d'un tri et rend un `GpuSorter` — qui garde des tampons de travail et doit vivre au moins jusqu'au `submit` des batches où on enregistre. **`s.sort_u32(b, keys, values, segment = 0, bits = 32)`** enregistre dans le batch `b` un **tri stable** des paires `(keys[i], values[i])` par clé, en place : clés et valeurs `uint32` (une valeur est typiquement la place de la paire, un indice). **`s.sort_u64(b, keys, values, segment = 0, bits = 64)`** fait de même avec des clés `uint64` (la carte doit avoir `SHADER_INT64`). Avec `segment = n > 0`, chaque série de `n` paires consécutives est triée pour elle seule (`n` divise la longueur) ; avec 0, tout le tampon forme un seul segment. La stabilité se voit aux valeurs : parmi des clés égales, elles gardent leur ordre. Le paramètre **`bits`** ne lit que les `bits` de poids faible des clés (`key & (2^bits - 1)`), les clés se déplaçant entières : une passe radix par 8 bits, donc moins de passes pour des clés qui tiennent sur peu de bits. Des valeurs d'une autre longueur, un segment qui ne divise pas la longueur, ou `bits` hors de 1..32 (1..64 pour `sort_u64`) lèvent un `GpuError` à l'appel ; le tri s'exécute au `submit`/`commit` du batch. Segments d'au plus 1024 clés : un seul dispatch, un réseau bitonique en mémoire de workgroup ; plus longs : un tri radix LSD par tuiles de 2048 clés, sans atomique ni sous-groupe.

Pour des clés `float64`, **`f64_sort_key(x.to_bits())`** transforme les bits du flottant en une clé `uint64` dont l'ordre non signé est l'ordre du flottant (-0.0 juste avant +0.0, les NaN au bit de signe levé avant -inf, les autres NaN après +inf) ; **`f64_from_sort_key`** est la transformation inverse. Dans un noyau, `kernel_f64_sort_key` / `kernel_f64_from_sort_key` font de même, et `s.f64_keys(b, words, inverse = false)` applique la transformation à tout un tampon de bits sur la carte :

```pat
"""std.gpu: gpu_sorter, a stable sort of key/value pairs on the device."""

from std.gpu import (
    f64_from_sort_key,
    f64_sort_key,
    gpu,
    gpu_buffer,
    gpu_sorter,
    GpuError,
    GpuBuffer,
)

def main() throws GpuError:
    """Sort pairs by key: whole buffer, segments, low bits, float64 keys.

    throws GpuError: no device, a kernel error, or a failed dispatch.
    """
    var dev = gpu()
    var s = gpu_sorter(dev)

    # a whole buffer of uint32 keys; each value is its pair's place, so the
    # equal keys show the sort is stable
    var keys: list[uint32] = [uint32(5), uint32(3), uint32(5), uint32(1), uint32(3)]
    var vals: list[uint32] = [uint32(0), uint32(1), uint32(2), uint32(3), uint32(4)]
    var bk: GpuBuffer[uint32] = gpu_buffer(dev, len(keys))
    var bv: GpuBuffer[uint32] = gpu_buffer(dev, len(vals))
    bk.write(keys)
    bv.write(vals)
    var b = dev.batch()
    s.sort_u32(b, bk, bv)
    b.submit()
    print(bk.read())
    print(bv.read())

    # segment = 2: each run of 2 pairs is sorted on its own
    var bk2: GpuBuffer[uint32] = gpu_buffer(dev, 4)
    var bv2: GpuBuffer[uint32] = gpu_buffer(dev, 4)
    bk2.write([uint32(9), uint32(7), uint32(8), uint32(6)])
    bv2.write([uint32(0), uint32(1), uint32(2), uint32(3)])
    var b2 = dev.batch()
    s.sort_u32(b2, bk2, bv2, 2)
    b2.submit()
    print(bk2.read())
    print(bv2.read())

    # bits = 8: the order reads the keys' low 8 bits, the keys move whole
    var bk3: GpuBuffer[uint32] = gpu_buffer(dev, 3)
    var bv3: GpuBuffer[uint32] = gpu_buffer(dev, 3)
    bk3.write([uint32(261), uint32(515), uint32(257)])
    bv3.write([uint32(0), uint32(1), uint32(2)])
    var b3 = dev.batch()
    s.sort_u32(b3, bk3, bv3, 0, 8)
    b3.submit()
    print(bk3.read())
    print(bv3.read())

    # float64 keys: f64_sort_key maps the bits to uint64 keys whose unsigned
    # order is the float's (-0.0 just before +0.0); sort_u64 sorts them,
    # f64_from_sort_key maps them back
    var xs: list[float] = [3.5, -1.25, 0.0, -0.0, 2.0]
    var words: list[uint64] = []
    for x in xs:
        words.append(f64_sort_key(x.to_bits()))
    var bw: GpuBuffer[uint64] = gpu_buffer(dev, len(words))
    var bv4: GpuBuffer[uint32] = gpu_buffer(dev, 5)
    bw.write(words)
    bv4.write([uint32(0), uint32(1), uint32(2), uint32(3), uint32(4)])
    var b4 = dev.batch()
    s.sort_u64(b4, bw, bv4)
    b4.submit()
    var back: list[float] = []
    for k in bw.read():
        back.append(float_from_bits(f64_from_sort_key(k)))
    print(back)
    print(bv4.read())
```

```sh
$ pat run gpu_sort.pat
[1, 3, 3, 5, 5]
[3, 1, 4, 0, 2]
[7, 9, 6, 8]
[1, 0, 3, 2]
[257, 515, 261]
[2, 1, 0]
[-1.25, -0.0, 0.0, 2.0, 3.5]
[1, 3, 2, 4, 0]
```

(les deux clés 3 gardent leurs places 1 et 4, les deux 5 les places 0 et 2 : le tri est stable ; avec `segment = 2`, `[9, 7]` et `[8, 6]` sont triés chacun de son côté ; avec `bits = 8`, ce sont les bits de poids faible qui ordonnent — 257 (1), 515 (3), 261 (5) — et les clés entières se déplacent ; sur les clés `float64`, -0.0 passe juste avant +0.0. `examples/gpu/sort_cases.pat` compare tout cela au tri stable du CPU sur des tampons de 1 à 2^20+3 clés et des segments de 1 à 100 000, `examples/gpu/sort_bench.pat` mesure : 10 000 segments de 20 000 paires en 819 ms sur un M2 Pro et 397 ms sur un RTX 3060, contre 1 397 ms et 2 706 ms pour le tri clé/valeur du CPU sur 8 threads.)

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
- Tampons de noyau en types à largeur fixe : `int32`, `uint32`, `float32`, `float16`, `uint64` (`GpuBuffer[int]` est refusé, message à l'appui) ; un tampon sans `var` est en lecture seule dans le noyau, `var` le rend réinscriptible (`c: var GpuBuffer[...]`) ; scalaires dans la signature, empaquetés par `<nom>__params(...)` pour `b.run`/`dispatch` ; fonctions de noyau à résultat (`@kernel def f(...) -> ...`), prenant aussi les tampons, l'`AtomicBuffer` et le `Workgroup` de leur appelant par nom (une fonction qui ne fait qu'écrire rend quand même une valeur, ignorée par `_ =`) ; `uint64` 64 bits dans le noyau, `Workgroup[uint64, N]` compris ; `buf[i] += x`, `range` à pas, `//`, `%`, `**`, constantes de module ; tableaux locaux de taille fixe `[x] * N` (une boucle de 1 à 16 pas à bornes littérales qui les indexe est déroulée) ; un `simd[T, 4]` combiné à un scalaire (`& | ^ << >>` compris), `==`/`!=` de deux vecteurs rendent un seul booléen.
- Tri stable sur la carte : `gpu_sorter(dev)` et `sort_u32`/`sort_u64(b, keys, values, segment = 0, bits = 32/64)` — tri en place par segments, sur les `bits` de poids faible des clés — avec `f64_sort_key`/`f64_from_sort_key` (et `kernel_f64_*` dans un noyau, `s.f64_keys`) pour les clés `float64`.
- Atomiques (`AtomicBuffer[T]` + `add`/`exchange`/...) et sous-groupes (`subgroup_add`, `subgroup_ballot`, ...) s'écrivent dans le noyau pat.
- `CoopMat` + `coop_load`/`coop_mul_add`/`coop_store` pour les tensor cores ; les formes sont comparées à celles de la carte à la compilation, `GpuError` nommante sinon.
- Côté hôte : `gpu()`, `gpu_buffer(dev, n)`, `write`/`read` (ou `write_array`/`read_array`), `read_range(offset, n)` / `read_range_into(p, offset, n)` / `write_range_from(p, offset, n)` pour une plage seulement, `dispatch(k, bufs, x, y, z)`, batches `dev.batch()` / `b.run(...)` / `b.run_indirect(k, args, params, counts, offset)` / `submit()`.
- Modes compilés seulement ; toutes les erreurs GPU sont des `GpuError` déclarées, attrapables.
