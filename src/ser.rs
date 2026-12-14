use std::{collections::HashSet, num::NonZeroUsize};

use pyo3::{
    exceptions::{PyRuntimeError, PyValueError},
    ffi::PyLong_Type,
    prelude::*,
    types::{
        PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple, PyType,
        iter::{BoundListIterator, BoundTupleIterator},
    },
};

use crate::{
    ext::{BorrowedCallable, PyDictExt, SafeBoundDictIterator},
    simd::str_find_special_byte,
    thunk_try,
};

type ThunkResult<'py, E> = crate::thunk::ThunkResult<(), E, Thunk<'py>>;

/// A serialization thunk.
struct Thunk<'py> {
    /// The item to be serialized next.
    item: Bound<'py, PyAny>,
    /// Continuation after the item is serialized.
    continuation: ThunkContinuation<'py>,
}

/// The continuation type of a serialization thunk.
enum ThunkContinuation<'py> {
    /// In-progress sequence serialization.
    SerializingSequence(SequenceIterator<'py>),
    /// In-progress dict serialization.
    SerializingDict(SafeBoundDictIterator<'py>),
    /// A value that was obtained from the object hook finished being
    /// serialized.  The original value given to the hook needs to be removed
    /// from the "seen" set.
    ///
    /// The `Bound` held is purely to keep the target object alive.  It's never
    /// read, which is why it's marked with `#[expect(dead_code)]`.  See the
    /// comment in any_to_json for an explanation.
    HookReplaced(#[expect(dead_code)] Bound<'py, PyAny>),
    Done,
}

/// Wrapper for Python sequence iterators (lists and tuples).
enum SequenceIterator<'py> {
    /// List iterator.
    List(BoundListIterator<'py>),
    /// Tuple iterator.
    Tuple(BoundTupleIterator<'py>),
}

impl<'py> From<BoundListIterator<'py>> for SequenceIterator<'py> {
    fn from(value: BoundListIterator<'py>) -> Self {
        Self::List(value)
    }
}

impl<'py> From<BoundTupleIterator<'py>> for SequenceIterator<'py> {
    fn from(value: BoundTupleIterator<'py>) -> Self {
        Self::Tuple(value)
    }
}

impl<'py> Iterator for SequenceIterator<'py> {
    type Item = Bound<'py, PyAny>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::List(list) => list.next(),
            Self::Tuple(tuple) => tuple.next(),
        }
    }
}

/// Create a JSON fragment from a `bytes` value, which must contain an
/// already-encoded JSON value.
///
/// If a fragment is encountered during serialization, the fragment contents are
/// emitted directly.  This can be used when one JSON-encoded value needs to be
/// placed inside of a structure that will be serialized to JSON, without the
/// overhead of deserializing it and re-serializing it.
///
/// By default, the provided `bytes` value is validated and an error thrown if
/// it does not contain valid JSON.  Specify `validate=False` to skip
/// validation.
///
/// Never bypass validation with untrusted input.  Disabling validation can
/// cause the output of serialization to be invalid JSON.  It can also change
/// the structure of the document in ways you may not intend, such as by adding
/// new keys to an object or closing the structure being serialized early.  For
/// example:
///
/// * A fragment of `b'"a","bar":"b"'` as a dict value will serialize as the
///   string `"a"` but also add a `"bar"` key to the dict.
/// * A fragment of `b'"a"],["b"'` serialized as a list item underneath another
///   list will serialize as the string `"a"` but also insert a new list into
///   the parent list, where the following items will be placed.
///
/// `depth_limit` is an optional positive integer that specifies how deep the
/// structure can be if validation is enabled.  If provided and the given
/// structure exceeds the depth limit during validation, an error will be
/// immediately raised.
#[pyclass(frozen)]
pub struct Fragment(Py<PyBytes>);

#[pymethods]
impl Fragment {
    #[new]
    #[pyo3(signature = (bytes, *, validate = true, depth_limit = None))]
    fn new<'py>(
        bytes: Bound<'py, PyBytes>,
        validate: bool,
        depth_limit: Option<NonZeroUsize>,
    ) -> PyResult<Self> {
        if validate {
            crate::de::validate_json(bytes.py(), bytes.as_bytes(), depth_limit)?;
        }

        Ok(Self(bytes.into()))
    }
}

/// Stack of addresses.
///
/// To make checks cheaper on deeply-nested structures, a HashSet is created
/// above a certain number of entries.  This makes lookup cheaper in that case,
/// without paying the hashing cost for shallow structures.
#[derive(Default)]
struct AddressStack {
    stack: Vec<usize>,
    set: Option<HashSet<usize>>,
}

impl AddressStack {
    /// Pushes an address onto the stack, if the stack does not already contain
    /// it.
    ///
    /// Returns `true` if the address was added or `false` if the stack contains
    /// it.
    pub fn push(&mut self, addr: usize) -> bool {
        // Threshold determined by benchmarks.  It's roughly the point at which
        // the set lookup becomes faster than a linear search of the vec.  The
        // exact cutoff depends on the hash function used and may depend on
        // hardware, so this threshold may not be perfectly optimal in all
        // cases, but is hopefully good enough.  Run benchmarks again if the
        // hash function changes.
        const SET_THRESHOLD: usize = 384;

        let exists = match &mut self.set {
            Some(set) => !set.insert(addr),
            None => self.stack.contains(&addr),
        };

        if exists {
            return false;
        }

        self.stack.push(addr);

        if self.set.is_none() && self.stack.len() == SET_THRESHOLD {
            self.set = Some(self.stack.iter().copied().collect());
        }

        true
    }

    /// Pops the address at the top of the stack.
    ///
    /// # Panics
    ///
    /// Will panic if the stack is empty.
    pub fn pop(&mut self) {
        let addr = self
            .stack
            .pop()
            .expect("pop() called on empty AddressStack");

        if let Some(set) = &mut self.set {
            let removed = set.remove(&addr);

            debug_assert!(removed, "popped address not present in set");
        }
    }
}

/// Serialization state.
struct State<'py> {
    buffer: Vec<u8>,
    object_hook: Option<BorrowedCallable<'py, 'py>>,
    object_stack: Option<AddressStack>,
}

impl<'py> State<'py> {
    /// Records that the given object has been seen, returning an error if it
    /// was previously seen.
    fn push_object<T>(&mut self, object: &Bound<'py, T>) -> PyResult<()> {
        if let Some(stack) = &mut self.object_stack
            && !stack.push(object.as_ptr().addr())
        {
            return Err(PyErr::new::<PyValueError, _>("cycle detected"));
        }

        Ok(())
    }

    /// Pops the top value from the stack of seen objects.
    fn pop_object(&mut self) {
        if let Some(stack) = &mut self.object_stack {
            stack.pop();
        }
    }
}

/// Serialize the given value to the buffer, possibly via an object hook.
#[inline(always)]
fn any_to_json<'py>(
    state: &mut State<'py>,
    value: &Bound<'py, PyAny>,
    hook_allowed: bool,
) -> ThunkResult<'py, PyErr> {
    // Try serializing the object first.
    let r = any_to_json_native(state, value);

    // If it's not a supported type, we have an object hook, and we are allowed
    // to use an object hook, use it to transform the value.
    let hook = match (&r, state.object_hook) {
        (ThunkResult::Err(AnyToJsonNativeError::UnsupportedType(_)), Some(h)) if hook_allowed => h,
        _ => return r.map_err(Into::into),
    };

    thunk_try!(state.push_object(value));
    let replacement = thunk_try!(hook.call1((value,)));

    // Return a thunk that will serialize the replacement value.  The
    // continuation will be checked by into_json, and if it's HookReplaced then
    // when we're called again, hook_allowed will be false, preventing the hook
    // from being called twice for the same value.
    ThunkResult::Thunk(Thunk {
        item: replacement,
        // HookReplaced stores the original value to keep it alive.  We replaced
        // it with another value, but it still needs to be in the "seen" set,
        // and the state tracks seen objects by pointer value.  Object hooks are
        // a special case where the normal code flow is not guaranteed to keep
        // the seen object alive (we hold strong references to objects being
        // serialized, but nothing is guaranteed to hold the value originally
        // passed to the object hook because an object hook could discard it,
        // causing it to be freed), so keeping a reference in the thunk
        // continuation is required.  Not doing this could allow the object's
        // address to be reused, causing a false "cycle detected" error if a new
        // object at the same memory location is serialized.
        continuation: ThunkContinuation::HookReplaced(value.clone()),
    })
}

/// Errors that can occur in [`any_to_json_native`].
enum AnyToJsonNativeError<'py> {
    /// The type of the provided value is not supported.
    UnsupportedType(Bound<'py, PyType>),

    /// An error occurred during serialization of a supported value.
    Serialization(PyErr),
}

impl From<PyErr> for AnyToJsonNativeError<'_> {
    fn from(value: PyErr) -> Self {
        AnyToJsonNativeError::Serialization(value)
    }
}

impl From<AnyToJsonNativeError<'_>> for PyErr {
    fn from(value: AnyToJsonNativeError<'_>) -> Self {
        match value {
            AnyToJsonNativeError::UnsupportedType(ty) => {
                PyErr::new::<PyValueError, _>(format!("cannot serialize type as JSON: {ty}",))
            }

            AnyToJsonNativeError::Serialization(e) => e,
        }
    }
}

/// Serialize the given value to the buffer.
///
/// The type of the value must be one of the types natively supported by this
/// library: None, bool, str, int, float, list, tuple, dict, or Fragment.
fn any_to_json_native<'py>(
    state: &mut State<'py>,
    value: &Bound<'py, PyAny>,
) -> ThunkResult<'py, AnyToJsonNativeError<'py>> {
    // The order here matters, as certain types will coerce in a cast.  For
    // example, we have to check bools before trying to cast to PyInt, because
    // bools will coerce to ints.
    if value.is_none() {
        state.buffer.extend(b"null");
    } else if value.is(PyBool::new(value.py(), true)) {
        state.buffer.extend(b"true");
    } else if value.is(PyBool::new(value.py(), false)) {
        state.buffer.extend(b"false");
    } else if let Ok(s) = value.cast::<PyString>() {
        string_to_json(&mut state.buffer, thunk_try!(s.to_str()));
    } else if let Ok(i) = value.cast::<PyInt>() {
        thunk_try!(int_to_json(&mut state.buffer, i));
    } else if let Ok(f) = value.cast::<PyFloat>().map(|f| f.value()) {
        if !f.is_finite() {
            return ThunkResult::Err(AnyToJsonNativeError::Serialization(PyErr::new::<
                PyValueError,
                _,
            >(
                "non-finite floating point number",
            )));
        }

        let mut buf = zmij::Buffer::new();
        state.buffer.extend(buf.format_finite(f).as_bytes());
    } else if let Ok(l) = value.cast::<PyList>() {
        thunk_try!(state.push_object(l));
        return list_to_json(state, l.iter().into()).map_err(|e| e.into());
    } else if let Ok(t) = value.cast::<PyTuple>() {
        thunk_try!(state.push_object(t));
        return list_to_json(state, t.iter().into()).map_err(|e| e.into());
    } else if let Ok(d) = value.cast::<PyDict>() {
        thunk_try!(state.push_object(d));
        return dict_to_json(state, d).map_err(|e| e.into());
    } else if let Ok(f) = value.cast::<Fragment>() {
        state.buffer.extend(f.get().0.as_bytes(value.py()));
    } else {
        return ThunkResult::Err(AnyToJsonNativeError::UnsupportedType(value.get_type()));
    }

    ThunkResult::Ok(())
}

#[cfg(not(any(Py_3_14, all(Py_3_13, not(Py_LIMITED_API)))))]
mod intparse {
    use pyo3::{Bound, PyErr, types::PyInt};

    /// A helper trait for reducing the cost of failure when extracting ints.
    ///
    /// # Safety
    ///
    /// `EXTRACTOR` must be a Python FFI function that accepts a valid pointer
    /// to a Python PyLong object, and it must return `ERROR_SENTINEL` on
    /// failure.
    unsafe trait FastExtractInt {
        const ERROR_SENTINEL: Self;
        const EXTRACTOR: unsafe extern "C" fn(*mut pyo3::ffi::PyObject) -> Self;
    }

    unsafe impl FastExtractInt for u64 {
        const ERROR_SENTINEL: Self = !0;
        const EXTRACTOR: unsafe extern "C" fn(*mut pyo3::ffi::PyObject) -> Self =
            pyo3::ffi::PyLong_AsUnsignedLongLong;
    }

    unsafe impl FastExtractInt for i64 {
        const ERROR_SENTINEL: Self = -1;
        const EXTRACTOR: unsafe extern "C" fn(*mut pyo3::ffi::PyObject) -> Self =
            pyo3::ffi::PyLong_AsLongLong;
    }

    /// Extracts an integer type from a [`PyInt`].
    ///
    /// This function will be faster in the case where extraction fails, because
    /// no `PyErr` is created and then discarded, as would be the case with the
    /// PyO3-based `.extract` mechanism.
    fn fast_extract_int<T: FastExtractInt + PartialEq>(v: &Bound<'_, PyInt>) -> Option<T> {
        // SAFETY: According to the safety constraints of FastExtractInt,
        // EXTRACTOR must accept a pointer to a Python PyLong object, which is
        // what the PyO3 type PyInt represents, and we accept a Bound<PyInt>.
        let r = unsafe { T::EXTRACTOR(v.as_ptr()) };

        if r == T::ERROR_SENTINEL && PyErr::occurred(v.py()) {
            // SAFETY: The only safety requirement for this function is that of
            // nearly every FFI function, which is that we hold the GIL.  This
            // must be the case since we accept a Bound argument.
            unsafe { pyo3::ffi::PyErr_Clear() };
            None
        } else {
            Some(r)
        }
    }

    // Support for older Python that doesn't provide PyLong_AsNativeBytes.
    pub fn try_write_int(buf: &mut Vec<u8>, i: &Bound<'_, PyInt>) -> bool {
        if let Some(v) = fast_extract_int::<i64>(i) {
            itoap::write_to_vec(buf, v);
            true
        } else {
            false
        }
    }
}

#[cfg(any(Py_3_14, all(Py_3_13, not(Py_LIMITED_API))))]
mod intparse {
    use pyo3::{Bound, types::PyInt};

    pub fn try_write_int(buf: &mut Vec<u8>, i: &Bound<'_, PyInt>) -> bool {
        let mut bytes = [0u8; 16];

        let r = unsafe {
            // SAFETY:
            //
            // * Must hold the GIL: we have a Bound<_> so we do.
            // * First argument must be a pointer to a PyLong object: it's
            //   derived from a Bound<PyInt>, so it must be.
            // * The second argument must be a pointer to a contiguous sequence
            //   of bytes, the length given in the third argument: the second is
            //   the pointer to the first element of a local byte array, and the
            //   third is its length.
            pyo3::ffi::PyLong_AsNativeBytes(
                i.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len().try_into().unwrap(),
                pyo3::ffi::Py_ASNATIVEBYTES_NATIVE_ENDIAN,
            )
        };

        if r == -1 {
            // SAFETY: Bound<_> proves we hold the GIL.
            unsafe { pyo3::ffi::PyErr_Clear() };
            false
        } else if r > bytes.len().try_into().unwrap() {
            false
        } else {
            itoap::write_to_vec(buf, i128::from_ne_bytes(bytes));
            true
        }
    }
}

/// Serialize the given int to the buffer.
#[inline(always)]
fn int_to_json(buf: &mut Vec<u8>, i: &Bound<'_, PyInt>) -> PyResult<()> {
    // Ask how many bits are in the number.  If less than 64, it will fit into
    // an i64.  We can extract a native i64 and format it without an allocation.
    //
    // Otherwise, we fall back to getting the Python repr, which allocates a
    // string.
    if !intparse::try_write_int(buf, i) {
        // SAFETY: We have a Bound<PyInt> so we know it's a PyLong underneath,
        // and we delegate the error checking to Bound::from_owned_ptr_or_err.
        // tp_repr must return a string/Unicode object, so the cast is also
        // safe.
        //
        // Calling PyLong_Type.tp_repr directly bypasses a bunch of checks
        // (including subtype checks) that i.repr() would otherwise call.  The
        // difference in time is significant (about 10%).
        let s: Bound<'_, PyString> = unsafe {
            Bound::from_owned_ptr_or_err(i.py(), (PyLong_Type.tp_repr.unwrap())(i.as_ptr()))?
                .cast_into_unchecked()
        };

        buf.extend(s.to_str()?.as_bytes());
    }

    Ok(())
}

/// Serialize the given string to the buffer.
fn string_to_json(buf: &mut Vec<u8>, s: &str) {
    let s = s.as_bytes();

    // We are going to push at least this many more bytes, but maybe more if
    // escape sequences are required.
    buf.reserve(s.len() + 2);

    buf.push(b'"');

    let spec_pos = str_find_special_byte(s);

    buf.extend(&s[..spec_pos]);

    for &b in &s[spec_pos..] {
        match b {
            b'\\' | b'"' => buf.extend([b'\\', b]),

            b' '.. => buf.push(b),

            0..b' ' => {
                const HEX_MAP: &[u8] = b"0123456789abcdef";

                buf.extend([
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX_MAP[usize::from((b & 0xf0) >> 4)],
                    HEX_MAP[usize::from(b & 0x0f)],
                ]);
            }
        }
    }

    buf.push(b'"');
}

/// Serialize the given list to the buffer.
fn list_to_json<'py>(
    state: &mut State<'py>,
    mut items: SequenceIterator<'py>,
) -> ThunkResult<'py, PyErr> {
    state.buffer.push(b'[');

    match items.next() {
        None => {
            state.buffer.push(b']');
            state.pop_object();
            ThunkResult::Ok(())
        }

        Some(item) => ThunkResult::Thunk(Thunk {
            item,
            continuation: ThunkContinuation::SerializingSequence(items),
        }),
    }
}

/// Continue serializing a list.
fn continue_list_to_json<'py>(
    state: &mut State<'py>,
    mut items: SequenceIterator<'py>,
) -> ThunkResult<'py, PyErr> {
    match items.next() {
        None => {
            state.buffer.push(b']');
            state.pop_object();
            ThunkResult::Ok(())
        }

        Some(item) => {
            state.buffer.push(b',');
            ThunkResult::Thunk(Thunk {
                item,
                continuation: ThunkContinuation::SerializingSequence(items),
            })
        }
    }
}

/// Serialize the given pair as a JSON object key and value.
fn write_dict_key<'py>(state: &mut State<'py>, key: &Bound<'py, PyAny>) -> PyResult<()> {
    // Like any_to_json_native, we have to be careful about order here in some
    // cases.  However, none of the types here will coerce to PyString, so we
    // test that first since it's the most likely.
    //
    // While Python's json module supports float keys, we do not.  This is
    // intentional, since floats can have different representations depending on
    // which library is doing the encoding.  The result is effectively
    // "non-portable" keys, which isn't useful.
    if let Ok(s) = key.cast::<PyString>() {
        string_to_json(&mut state.buffer, s.to_str()?);
    } else if key.is(PyBool::new(key.py(), true)) {
        state.buffer.extend(b"\"true\"");
    } else if key.is(PyBool::new(key.py(), false)) {
        state.buffer.extend(b"\"false\"");
    } else if let Ok(i) = key.cast::<PyInt>() {
        // None of the characters in an int will need to be escaped.
        state.buffer.push(b'"');
        int_to_json(&mut state.buffer, i)?;
        state.buffer.push(b'"');
    } else if key.is_none() {
        state.buffer.extend(b"\"null\"");
    } else {
        return Err(PyErr::new::<PyValueError, _>(format!(
            "cannot serialize key type: {}",
            key.get_type(),
        )));
    }

    state.buffer.push(b':');

    Ok(())
}

/// Serialize the given dict to the buffer.
fn dict_to_json<'py>(state: &mut State<'py>, dict: &Bound<'py, PyDict>) -> ThunkResult<'py, PyErr> {
    state.buffer.push(b'{');

    let mut items = dict.iter_safe();

    match items.next() {
        None => {
            state.buffer.push(b'}');
            state.pop_object();
            ThunkResult::Ok(())
        }

        Some(Err(e)) => ThunkResult::Err(PyRuntimeError::new_err(e.to_string())),

        Some(Ok((key, value))) => {
            thunk_try!(write_dict_key(state, &key));
            ThunkResult::Thunk(Thunk {
                item: value,
                continuation: ThunkContinuation::SerializingDict(items),
            })
        }
    }
}

/// Continue serializing a dict.
fn continue_dict_to_json<'py>(
    state: &mut State<'py>,
    mut items: SafeBoundDictIterator<'py>,
) -> ThunkResult<'py, PyErr> {
    match items.next() {
        None => {
            state.buffer.push(b'}');
            state.pop_object();
            ThunkResult::Ok(())
        }

        Some(Err(e)) => ThunkResult::Err(PyRuntimeError::new_err(e.to_string())),

        Some(Ok((key, value))) => {
            state.buffer.push(b',');
            thunk_try!(write_dict_key(state, &key));
            ThunkResult::Thunk(Thunk {
                item: value,
                continuation: ThunkContinuation::SerializingDict(items),
            })
        }
    }
}

/// Serialize the given value as JSON.
pub fn into_json<'py>(
    value: Bound<'py, PyAny>,
    object_hook: Option<BorrowedCallable<'py, 'py>>,
    check_circular: bool,
) -> PyResult<Vec<u8>> {
    let mut state = State {
        buffer: vec![],
        object_hook,
        object_stack: check_circular.then(Default::default),
    };

    let mut stack = vec![];

    let mut last_result = ThunkResult::Thunk(Thunk {
        item: value,
        continuation: ThunkContinuation::Done,
    });

    loop {
        last_result = match last_result {
            ThunkResult::Err(e) => return Err(e),

            ThunkResult::Thunk(op) => {
                // Object hooks aren't allowed to be called again on values they
                // just returned (e.g. if the hook returns a value that can't be
                // serialized, either).
                let hook_allowed = !matches!(op.continuation, ThunkContinuation::HookReplaced(_));
                stack.push(op.continuation);

                any_to_json(&mut state, &op.item, hook_allowed)
            }

            ThunkResult::Ok(()) => match stack.pop().unwrap() {
                ThunkContinuation::SerializingSequence(iter) => {
                    continue_list_to_json(&mut state, iter)
                }

                ThunkContinuation::SerializingDict(iter) => continue_dict_to_json(&mut state, iter),

                ThunkContinuation::HookReplaced(_) => {
                    state.pop_object();
                    ThunkResult::Ok(())
                }

                ThunkContinuation::Done => break,
            },
        };
    }

    Ok(state.buffer)
}
