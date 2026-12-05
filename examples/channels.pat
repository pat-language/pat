"""Channels between tasks: workers pulling batches and keeping their
state, the results put back in order; a bounded queue's backpressure;
an atomic counter shared by many tasks."""

from std.sync import Atomic, Channel

class Batch:
    """A batch of numbers to work on.

    index: its place in the input.
    values: the numbers.
    """
    index: int
    values: list[int]

class Hits:
    """A batch's result.

    index: the batch's place in the input.
    total: the sum of the squares of its numbers.
    """
    index: int
    total: int

class Work:
    """A worker's state, kept across every batch it pulls.

    scratch: the squares of the batch at hand (its room reused).
    batches: the batches done.
    """
    scratch: list[int]
    batches: int

def align(w: var Work, b: Batch) -> Hits:
    """Square a batch's numbers into the worker's scratch room, then sum.

    w: the worker's state.
    b: the batch.
    returns: the batch's result.
    """
    w.scratch.clear()
    for v in b.values:
        w.scratch.append(v * v)
    var total = 0
    for s in w.scratch:
        total += s
    w.batches += 1
    return Hits(b.index, total)

def worker(jobs: Channel[Batch], done: Channel[Hits]) -> int:
    """Work through every batch pulled from `jobs`, one `Work` for all.

    jobs: the batches.
    done: their results, each sent as it is done.
    returns: the batches this worker did.
    """
    var w = Work([], 0)
    while true:
        match jobs.recv():
            case Some(b):
                done.send(align(w, b))
            case None:
                return w.batches

def batches(n: int) -> list[Batch]:
    """The input: `n` batches of growing numbers.

    n: the batch count.
    returns: the batches.
    """
    var out: list[Batch] = []
    for i in range(n):
        out.append(Batch(i, [i, i + 1, i + 2]))
    return out

def producer(q: Channel[int], n: int):
    """Send 0 to n - 1 into a bounded queue, then close it.

    q: the queue (its bound holds the producer back).
    n: the count.
    """
    for i in range(n):
        q.send(i)
    q.close()

def bump(c: Atomic, times: int):
    """Add one to a shared counter, `times` times.

    c: the counter.
    times: the additions.
    """
    for i in range(times):
        c.add(1)

def main():
    """Workers and a collector; backpressure; an atomic counter."""
    # four workers pull twelve batches; the results come back in any
    # order and are put back in the input's
    var jobs: Channel[Batch] = Channel(8)
    var done: Channel[Hits] = Channel(0)
    var ts: list[Task[int]] = []
    for i in range(4):
        ts.append(spawn worker(jobs.clone(), done))
    var input = batches(12)
    for b in move input:
        jobs.send(b)
    jobs.close()
    var did = 0
    for t in move ts:
        did += t.join()
    print("batches done:", did, "results queued:", done.len(), done)
    done.close()
    var totals: list[int] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    while true:
        match done.recv():
            case Some(h):
                totals[h.index] = h.total
            case None:
                break
    print(totals)
    print("drained:", done.try_recv().is_none(), done.recv().is_none(), done)
    # a bounded queue: the producer waits while three items are queued
    var q: Channel[int] = Channel(3)
    var p = spawn producer(q, 20)
    var sum = 0
    var most = 0
    while true:
        if q.len() > most:
            most = q.len()
        match q.recv():
            case Some(x):
                sum += x
            case None:
                break
    p.join()
    print("sum:", sum, "within the bound:", most <= 3)
    # one counter, eight tasks
    var c = Atomic(0)
    var bumpers: list[Task[none]] = []
    for i in range(8):
        bumpers.append(spawn bump(c.clone(), 1000))
    for t in move bumpers:
        t.join()
    print("count:", c.load(), c)
    print(c.compare_exchange(8000, 1), c.compare_exchange(8000, 2), c.load())
    c.store(41)
    print(c.add(1), c)
