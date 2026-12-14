from typing import Any, Callable, Optional, Union, IO, TextIO, final

def load(
    file: IO,
    *,
    object_hook: Optional[Callable[[dict[str, Any]], Any]] = None,
    depth_limit: Optional[int] = None,
) -> Any: ...

def loadb(
    json: Union[bytes, str],
    *,
    object_hook: Optional[Callable[[dict[str, Any]], Any]] = None,
    depth_limit: Optional[int] = None,
) -> Any: ...

def loads(
    json: Union[bytes, str],
    *,
    object_hook: Optional[Callable[[dict[str, Any]], Any]] = None,
    depth_limit: Optional[int] = None,
) -> Any: ...

def dump(
    value: Any,
    file: TextIO,
    *,
    object_hook: Optional[Callable[[Any], Any]] = None,
    check_circular: bool = True,
) -> None: ...

def dumpb(
    value: Any,
    *,
    object_hook: Optional[Callable[[Any], Any]] = None,
    check_circular: bool = True,
) -> bytes: ...

def dumps(
    value: Any,
    *,
    object_hook: Optional[Callable[[Any], Any]] = None,
    check_circular: bool = True,
) -> str: ...

@final
class Fragment:
    def __new__(
        cls,
        bytes: bytes,
        *,
        validate: bool = True,
        depth_limit: Optional[int] = None,
    ) -> "Fragment": ...

__all__ = ['loads', 'load', 'loadb', 'dumps', 'dumpb', 'dump', 'Fragment']
