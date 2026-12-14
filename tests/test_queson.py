import pytest

import queson
import functools
import io
import json
import math
import typing

from pathlib import Path

def test_jsontestsuite() -> None:
    testsdir = Path(__file__).resolve().parent.parent / 'external/JSONTestSuite/test_parsing'

    for file in testsdir.iterdir():
        if file.is_file():
            try:
                with open(file, 'rb') as f:
                    content = f.read()

                try:
                    result = queson.loadb(content)
                    err = None
                except ValueError as e:
                    err = e
                except Exception as e:
                    raise RuntimeError('raised exception was not a ValueError') from e

                if err is not None and file.name.startswith('y_'):
                    raise RuntimeError(f"parsing failed") from err

                if err is None:
                    if file.name.startswith('n_'):
                        raise RuntimeError(f"parsing succeeded when it shouldn't")

                    # Test serialization.
                    assert queson.loadb(queson.dumpb(result)) == result

                    # Only compare to json.loads() for tests that must succeed,
                    # because json.loads() is allowed to fail for other tests.
                    if file.name.startswith('y_'):
                        assert json.loads(content) == result
            except Exception as e:
                raise RuntimeError(f"test case {file.name} failed") from e

def test_jsontestsuite_streaming() -> None:
    testsdir = Path(__file__).resolve().parent.parent / 'external/JSONTestSuite/test_parsing'

    for file in testsdir.iterdir():
        if file.is_file():
            try:
                try:
                    with open(file, 'r', encoding='utf8') as f:
                        result = queson.load(f)
                    err = None
                except ValueError as e:
                    err = e
                except Exception as e:
                    raise RuntimeError('raised exception was not a ValueError') from e

                if err is not None and file.name.startswith('y_'):
                    raise RuntimeError(f"parsing failed") from err

                if err is None:
                    if file.name.startswith('n_'):
                        raise RuntimeError(f"parsing succeeded when it shouldn't")

                    # Test serialization.
                    ser = io.StringIO()
                    queson.dump(result, ser)
                    assert queson.loads(ser.getvalue()) == result

                    # Only compare to json.loads() for tests that must succeed,
                    # because json.loads() is allowed to fail for other tests.
                    if file.name.startswith('y_'):
                        with open(file, 'r', encoding='utf8') as f:
                            assert json.load(f) == result
            except Exception as e:
                raise RuntimeError(f"test case {file.name} failed") from e

def test_benchmark_testfiles() -> None:
    testsdir = Path(__file__).resolve().parent.parent / 'benchmarks/testfiles'

    for file in testsdir.iterdir():
        if file.is_file():
            try:
                with open(file, 'rb') as f:
                    content = f.read()

                result = queson.loadb(content)

                assert result == json.loads(content)

                # Test serialization.
                assert queson.loadb(queson.dumpb(result)) == result
            except Exception as e:
                raise RuntimeError(f"test case {file.name} failed") from e

class HookCalledTooOften(Exception):
    pass

def bounded_hook(hook: typing.Callable[[typing.Any], typing.Any], limit: int = 1000) -> typing.Callable[[typing.Any], typing.Any]:
    """
    Wraps an object hook so that it raises HookCalledTooOften after being
    called `limit` times.

    Without cycle detection through object hooks, the cycle tests below would
    never terminate.  This turns that failure mode into a test failure.
    """
    calls = 0

    def wrapper(v: typing.Any) -> typing.Any:
        nonlocal calls
        calls += 1

        if calls > limit:
            raise HookCalledTooOften()

        return hook(v)

    return wrapper

class CustomValue:
    def __init__(self, value: typing.Any) -> None:
        self.value = value

    def __eq__(self, other: typing.Any) -> bool:
        return isinstance(other, CustomValue) and self.value == other.value

def test_loadb_objecthook() -> None:
    def hook(v: dict[str, typing.Any]) -> typing.Any:
        if v.get('type') == '$custom':
            return CustomValue(v['value'])

        return v

    result = queson.loadb('{"foo":"bar","custom":{"type":"$custom","value":42}}', object_hook=hook)

    assert result == {
        "foo": "bar",
        "custom": CustomValue(42),
    }

def test_dumpb_objecthook() -> None:
    def hook(v: typing.Any) -> typing.Any:
        if isinstance(v, CustomValue):
            return {"type": "$custom", "value": v.value}

        return v

    result = queson.dumpb({
        "foo": "bar",
        "custom": CustomValue(42),
    }, object_hook=hook)

    parsed = queson.loadb(result)

    assert parsed == {
        "foo": "bar",
        "custom": {
            "type": "$custom",
            "value": 42,
        },
    }

def test_loadb_objecthook_passes_error() -> None:
    def hook(v: typing.Any) -> None:
        raise RuntimeError('from hook')

    with pytest.raises(RuntimeError) as e:
        queson.loadb('{}', object_hook=hook)

    assert str(e.value) == 'from hook'

def test_dumpb_objecthook_passes_error() -> None:
    def hook(v: typing.Any) -> None:
        raise RuntimeError('from hook')

    with pytest.raises(RuntimeError) as e:
        queson.dumpb(CustomValue(42), object_hook=hook)

    assert str(e.value) == 'from hook'

def test_dumpb_invalid_values_raise_valueerror() -> None:
    for case in [
        math.inf,
        -math.inf,
        math.nan,
        CustomValue(42),
        {1.2: 3},
    ]:
        with pytest.raises(ValueError):
            queson.dumpb(case)

def test_fragment_validation() -> None:
    with pytest.raises(ValueError):
        queson.Fragment(b'{')

    queson.Fragment(b'{', validate=False)

def test_fragment() -> None:
    result = queson.dumpb([
        {},
        queson.Fragment(b'[1]'),
        queson.Fragment(b'[', validate=False),
    ])

    assert result == b'[{},[1],[]'

# Fuzzing found this case: if loadb() input contains a float that overflows, it
# was resulting in infinity, which could not be serialized back successfully
# with dumpb().  loadb() was changed to raise a ValueError if parsing encounters
# a non-finite float.
def test_float_overflow() -> None:
    with pytest.raises(ValueError):
        queson.loadb(b'1e3322')

def test_deep_structure() -> None:
    source = b'[' * 1000000 + b']' * 1000000

    # Construct a fragment with validation instead of deserializing.  This test
    # is intended to verify that the heap-based stack allows arbitrarily-deep
    # structures to be deserialized, and the validation code uses the same
    # function as deserialization, just without producing any Python objects.
    # Allocating all of those Python objects takes a very long time, whereas
    # validation finishes very quickly while still exercising the same code we
    # are trying to test.
    queson.Fragment(source, validate=True)

def test_depth_limit() -> None:
    source = b'[' * 1000000 + b']' * 1000000

    with pytest.raises(ValueError):
        queson.loadb(source, depth_limit=10000)

def test_circular() -> None:
    cycle: list[typing.Any] = []
    cycle.append(cycle)

    with pytest.raises(ValueError):
        queson.dumpb(cycle, check_circular=True)

def test_specific_depth_limit() -> None:
    source = b'[{"...":"...","arg":[[[[[[[[[[[[[1]]]]]]]]]]]]]}]'

    with pytest.raises(ValueError):
        queson.loadb(source, depth_limit=15)

    queson.loadb(source, depth_limit=16)

class Node:
    def __init__(self) -> None:
        self.other: typing.Any = None

def test_circular_through_objecthook() -> None:
    # The hook returns a new dict on every call, so the cycle passes through a
    # different container each time and only the hooked object repeats.
    node = Node()
    node.other = node

    with pytest.raises(ValueError, match='cycle'):
        queson.dumpb(node, object_hook=bounded_hook(lambda v: {'other': v.other}))

def test_circular_through_objecthook_wrapping_input() -> None:
    with pytest.raises(ValueError, match='cycle'):
        queson.dumpb(CustomValue(42), object_hook=bounded_hook(lambda v: [v]))

def test_circular_through_objecthook_indirect() -> None:
    a = Node()
    b = Node()
    a.other = b
    b.other = a

    with pytest.raises(ValueError, match='cycle'):
        queson.dumpb([a], object_hook=bounded_hook(lambda v: {'other': v.other}))

def test_objecthook_shared_value_is_not_circular() -> None:
    # The same hooked object appearing several times without a cycle must not
    # be reported as a cycle.
    shared = CustomValue(42)

    result = queson.dumpb(
        [shared, {'a': shared}, [shared]],
        object_hook=bounded_hook(lambda v: {'value': v.value}),
    )

    assert queson.loadb(result) == [{'value': 42}, {'a': {'value': 42}}, [{'value': 42}]]

def test_objecthook_not_applied_to_own_result() -> None:
    hook = bounded_hook(lambda v: CustomValue(v.value + 1), limit=10)

    with pytest.raises(ValueError, match='cannot serialize'):
        queson.dumpb(CustomValue(42), object_hook=hook)

def test_objecthook_discarding_original_is_not_circular() -> None:
    # The serializer tracks seen objects by address.  Here the hook drops the
    # last other reference to the original value, then a new object of the
    # same type (and therefore likely the same address, if the original were
    # freed) is hooked while the original's replacement is still being
    # serialized.  This must not be reported as a cycle.
    #
    # Whether the freed address is actually reused depends on allocator state,
    # so repeat the scenario.  A correct implementation keeps the original
    # alive and can never fail here; repetition only increases the chance of
    # catching a broken one.
    class Victim:
        pass

    class Trigger:
        pass

    for _ in range(100):
        parent: list[typing.Any] = [Victim()]
        first = True

        def hook(v: typing.Any) -> typing.Any:
            nonlocal first

            if isinstance(v, Victim):
                if first:
                    first = False
                    parent.clear()
                    return [Trigger()]

                return 'victim'

            if isinstance(v, Trigger):
                return [Victim()]

            return v

        assert queson.loadb(queson.dumpb(parent, object_hook=bounded_hook(hook))) == [[['victim']]]

# A \u escape must be followed by exactly four hex digits.  Rust's
# u16::from_str_radix accepts a leading '+', which caused "\u+041" to be
# accepted as "A".  Other parsers reject it, so accepting it (including when
# validating a Fragment, which is then emitted verbatim) creates a parser
# differential.
@pytest.mark.parametrize('source', [
    b'"\\u+041"',
    b'"\\u+0e9"',
    b'["x\\u+041y"]',
    b'{"\\u+041": 1}',
])
def test_unicode_escape_rejects_sign(source: bytes) -> None:
    with pytest.raises(ValueError):
        queson.loadb(source)

    with pytest.raises(ValueError):
        queson.loads(source.decode())

    with pytest.raises(ValueError):
        queson.Fragment(source)

def test_unicode_escape_accepts_hex_digits() -> None:
    assert queson.loadb(b'["\\u0041", "\\u00e9", "\\u00E9", "\\ud83d\\ude00"]') == ['A', 'é', 'é', '\U0001f600']
    queson.Fragment(b'"\\u0041\\u00e9\\ud83d\\ude00"')

# object_hook used to accept only Python functions (def and lambda), so any
# other callable raised TypeError.  It must accept any callable, like the
# hooks in the json module do.

class HookHolder:
    def load_hook(self, v: dict[str, typing.Any]) -> typing.Any:
        return ('bound method', v['a'])

    def dump_hook(self, v: typing.Any) -> typing.Any:
        return {'value': v.value}

class CallableLoadHook:
    def __call__(self, v: dict[str, typing.Any]) -> typing.Any:
        return ('callable instance', v['a'])

class CallableDumpHook:
    def __call__(self, v: typing.Any) -> typing.Any:
        return {'value': v.value}

LOADERS: list[typing.Callable[..., typing.Any]] = [
    lambda **kw: queson.loads('{"a": 1}', **kw),
    lambda **kw: queson.loadb(b'{"a": 1}', **kw),
    lambda **kw: queson.load(io.StringIO('{"a": 1}'), **kw),
]

def dump_to_str(v: typing.Any, **kw: typing.Any) -> str:
    out = io.StringIO()
    queson.dump(v, out, **kw)
    return out.getvalue()

DUMPERS: list[typing.Callable[..., str]] = [
    lambda v, **kw: queson.dumps(v, **kw),
    lambda v, **kw: queson.dumpb(v, **kw).decode(),
    dump_to_str,
]

@pytest.mark.parametrize('load', LOADERS, ids=['loads', 'loadb', 'load'])
@pytest.mark.parametrize('hook, expected', [
    pytest.param(functools.partial(lambda tag, v: (tag, v['a']), 'partial'), ('partial', 1), id='partial'),
    pytest.param(HookHolder().load_hook, ('bound method', 1), id='bound-method'),
    pytest.param(CallableLoadHook(), ('callable instance', 1), id='callable-instance'),
    pytest.param(len, 1, id='builtin'),
    pytest.param(CustomValue, CustomValue({'a': 1}), id='class'),
])
def test_load_objecthook_accepts_any_callable(
    load: typing.Callable[..., typing.Any],
    hook: typing.Callable[[dict[str, typing.Any]], typing.Any],
    expected: typing.Any,
) -> None:
    assert load(object_hook=hook) == expected

@pytest.mark.parametrize('dump', DUMPERS, ids=['dumps', 'dumpb', 'dump'])
@pytest.mark.parametrize('hook', [
    pytest.param(functools.partial(lambda key, v: {key: v.value}, 'value'), id='partial'),
    pytest.param(HookHolder().dump_hook, id='bound-method'),
    pytest.param(CallableDumpHook(), id='callable-instance'),
    pytest.param(vars, id='builtin'),
])
def test_dump_objecthook_accepts_any_callable(
    dump: typing.Callable[..., str],
    hook: typing.Callable[[typing.Any], typing.Any],
) -> None:
    assert queson.loads(dump(CustomValue(42), object_hook=hook)) == {'value': 42}

ALL_HOOK_CALLS: list[typing.Callable[..., typing.Any]] = LOADERS + [
    lambda **kw: queson.dumps(1, **kw),
    lambda **kw: queson.dumpb(1, **kw),
    lambda **kw: queson.dump(1, io.StringIO(), **kw),
]
ALL_HOOK_CALL_IDS = ['loads', 'loadb', 'load', 'dumps', 'dumpb', 'dump']

@pytest.mark.parametrize('call', ALL_HOOK_CALLS, ids=ALL_HOOK_CALL_IDS)
@pytest.mark.parametrize('hook', [
    pytest.param(5, id='int'),
    pytest.param('not callable', id='str'),
    pytest.param([len], id='list'),
])
def test_objecthook_rejects_non_callable(
    call: typing.Callable[..., typing.Any],
    hook: typing.Any,
) -> None:
    with pytest.raises(TypeError, match='callable'):
        call(object_hook=hook)

@pytest.mark.parametrize('call', ALL_HOOK_CALLS, ids=ALL_HOOK_CALL_IDS)
def test_objecthook_none_is_accepted(call: typing.Callable[..., typing.Any]) -> None:
    call(object_hook=None)

def test_invalid_objecthook_has_no_file_side_effects() -> None:
    # The hook must be rejected before load() reads from the file or dump()
    # writes to it; reading from a pipe or socket cannot be undone.
    class Reader(io.StringIO):
        reads = 0

        def read(self, size: typing.Optional[int] = -1, /) -> str:
            self.reads += 1
            return super().read(size)

    # Deliberately the wrong type, to test the runtime check.
    bad_hook: typing.Any = 5

    reader = Reader('{}')

    with pytest.raises(TypeError):
        queson.load(reader, object_hook=bad_hook)

    assert reader.reads == 0

    out = io.StringIO()

    with pytest.raises(TypeError):
        queson.dump(1, out, object_hook=bad_hook)

    assert out.getvalue() == ''
