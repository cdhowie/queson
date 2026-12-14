use std::{
    fmt::Display,
    iter::FusedIterator,
    ops::Deref,
    panic::{AssertUnwindSafe, catch_unwind},
};

use pyo3::{
    Borrowed, Bound, FromPyObject, PyAny, PyErr,
    exceptions::PyTypeError,
    types::{PyAnyMethods, PyDictMethods, iter::BoundDictIterator},
};

pub trait PyDictExt<'py> {
    /// "Safe" version of dict iteration that does not panic.
    ///
    /// This iterator is a wrapper around [`BoundDictIterator`] that catches
    /// panics and converts them to `Err`.  This prevents a panic when a dict is
    /// mutated while it is iterated.
    fn iter_safe(&self) -> SafeBoundDictIterator<'py>;
}

impl<'py, T> PyDictExt<'py> for T
where
    T: PyDictMethods<'py>,
{
    fn iter_safe(&self) -> SafeBoundDictIterator<'py> {
        SafeBoundDictIterator::new(self.iter())
    }
}

/// "Safe" dict iterator that does not panic.
///
/// This iterator is a wrapper around [`BoundDictIterator`] that catches panics
/// and converts them to `Err`.  This prevents a panic when a dict is mutated
/// while it is iterated.
///
/// Note that this iterator is fused, both after `None` and `Some(Err(_))` is
/// returned.  Once an error is returned, the inner iterator is poisoned and all
/// future calls would return another error.  The fusing performed by this
/// wrapper prevents that, and guarantees that no more elements will be produced
/// after an `Err`.
pub struct SafeBoundDictIterator<'py> {
    iter: BoundDictIterator<'py>,
    done: bool,
}

impl<'py> SafeBoundDictIterator<'py> {
    pub fn new(iter: BoundDictIterator<'py>) -> Self {
        Self { iter, done: false }
    }
}

#[derive(Debug)]
pub struct SafeBoundDictIteratorError(Option<&'static str>);

impl Display for SafeBoundDictIteratorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "dict iteration failed: {}",
            self.0.unwrap_or("unknown error"),
        )
    }
}

impl std::error::Error for SafeBoundDictIteratorError {}

impl<'py> Iterator for SafeBoundDictIterator<'py> {
    type Item = Result<(Bound<'py, PyAny>, Bound<'py, PyAny>), SafeBoundDictIteratorError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }

        let r = catch_unwind(AssertUnwindSafe(|| self.iter.next()))
            .map_err(|e| SafeBoundDictIteratorError(e.downcast_ref::<&'static str>().copied()))
            .transpose();

        self.done = matches!(r, None | Some(Err(_)));

        r
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self.done {
            false => self.iter.size_hint(),
            true => (0, Some(0)),
        }
    }
}

impl FusedIterator for SafeBoundDictIterator<'_> {}

/// Wrapper around a borrowed `PyAny` that requires the contained object to be
/// callable.
#[derive(Clone, Copy)]
pub struct BorrowedCallable<'a, 'py>(Borrowed<'a, 'py, PyAny>);

impl<'a, 'py> FromPyObject<'a, 'py> for BorrowedCallable<'a, 'py> {
    type Error = PyErr;

    fn extract(obj: Borrowed<'a, 'py, PyAny>) -> Result<Self, Self::Error> {
        if obj.is_callable() {
            Ok(BorrowedCallable(obj))
        } else {
            Err(PyTypeError::new_err(
                "object_hook must be None or a callable",
            ))
        }
    }
}

impl<'a, 'py> Deref for BorrowedCallable<'a, 'py> {
    type Target = Borrowed<'a, 'py, PyAny>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
