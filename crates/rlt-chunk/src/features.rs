//! Building feature strings as Java does (UTF-16 concatenation) and resolving them to predicates.

use crate::maxent::GisModel;

/// Something a feature string can be concatenated from.
pub(crate) trait Piece {
    /// Appends the piece's UTF-16 code units to `buf`.
    fn put(&self, buf: &mut Vec<u16>);
}

impl Piece for &str {
    fn put(&self, buf: &mut Vec<u16>) {
        buf.extend(self.encode_utf16());
    }
}

impl Piece for &[u16] {
    fn put(&self, buf: &mut Vec<u16>) {
        buf.extend_from_slice(self);
    }
}

impl Piece for &Vec<u16> {
    fn put(&self, buf: &mut Vec<u16>) {
        buf.extend_from_slice(self);
    }
}

impl Piece for u16 {
    fn put(&self, buf: &mut Vec<u16>) {
        buf.push(*self);
    }
}

/// Collects the predicate ids of the features a context generator emits, in emission order.
///
/// A feature the model does not know is dropped, which is what `ArrayMath.sumFeatures` does with
/// the null `Context` it maps to (ArrayMath.java:107).
pub(crate) struct Features<'m> {
    model: &'m GisModel,
    pub(crate) buf: Vec<u16>,
    pub(crate) preds: Vec<u32>,
}

impl<'m> Features<'m> {
    pub(crate) fn new(model: &'m GisModel) -> Self {
        Self {
            model,
            buf: Vec::with_capacity(64),
            preds: Vec::with_capacity(64),
        }
    }

    /// Resolves the feature in `buf` and records it if the model knows it.
    pub(crate) fn commit(&mut self) {
        if let Some(id) = self.model.pred(&self.buf) {
            self.preds.push(id);
        }
    }
}

/// Emits one feature, the concatenation of the given pieces: `feat!(f; "w=", word)`.
macro_rules! feat {
    ($f:expr; $($piece:expr),+ $(,)?) => {{
        $f.buf.clear();
        $( $crate::features::Piece::put(&$piece, &mut $f.buf); )+
        $f.commit();
    }};
}
pub(crate) use feat;
