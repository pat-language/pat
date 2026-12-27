# names: Event
# calls: sync
"""std.future's Event (Python's `asyncio.Event`), in every mode: a flag
futures wait on. The state lives in the mode's executor: the compiled
modes' runtime (platform.c's `pat_future_event_*`, through std.sync's
`__event_*`), the interpreter's own builtins of those names
(src/interp/aio.rs). Its handle is a pointer, so an Event is neither
Send nor Sync: it stays on its event loop's thread."""

class Event:
    """A flag futures wait on (Python's `asyncio.Event`): `wait()`
    completes once it is set; `set()` wakes every future waiting.

    __h: the state's handle.
    """
    __h: ptr[uint8] = __event_new()

    def set(self):
        """Set it: every future waiting on it is woken (each completes,
        even if the event is cleared before it runs again)."""
        __event_set(self.__h)

    def clear(self):
        """Clear it: a later `wait()` waits again."""
        __event_clear(self.__h)

    def is_set(self) -> bool:
        """Is it set?

        returns: whether it is.
        """
        return __event_is_set(self.__h)

    def wait(self) -> Future[none]:
        """Wait until it is set (at once when it is already).

        returns: the future of the wait.
        """
        return __event_wait_on(self)

    def drop(own self):
        """Let its state go."""
        __event_free(self.__h)

async def __event_wait_on(e: Event) -> none:
    """`e.wait()`: its future holds the event.

    e: the event.
    """
    __event_wait(e.__h)
